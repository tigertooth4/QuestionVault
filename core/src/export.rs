//! 组卷导出：ExamSpec（题目 ID 列表）→ ctexart LaTeX →（可选）tectonic 编译 PDF。
//!
//! - 两种模式：题目模式（剥掉 "## 答案" 之后的内容）、题目+答案模式（答案统一附卷末）；
//! - ```tikz 代码块原样展开进 .tex（矢量、可再编辑），位图走 \includegraphics；
//! - 始终保留 .tex 供教师手工微调；PDF 编译是尽力而为（tectonic 可用才编译）。

use crate::db::IndexDb;
use crate::model::QuestionRecord;
use crate::vault::Vault;
use anyhow::{Context, Result};
use chrono::Datelike;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExamMode {
    QuestionsOnly,
    WithAnswers,
}

const PREAMBLE: &str = r#"
\documentclass[11pt]{ctexart}
\usepackage[a4paper,margin=2.2cm]{geometry}
\usepackage{amsmath,amssymb,amsthm}
\usepackage{graphicx}
\usepackage{tikz}
\usepackage[most]{tcolorbox}
\usepackage{enumitem}
\setlist{nosep}
\newtcolorbox{questionbox}{colback=blue!2!white,colframe=blue!40!black,boxrule=0.4pt,arc=1mm,left=6pt,right=6pt,top=4pt,bottom=4pt}
\title{__TITLE__}
\author{}
\date{}
"#;

/// v0.31.0 内置题目模板：模板未提供 `% ==QUESTION==` 段时使用，输出与旧版逐字节一致
/// （第 N 题 + 右侧小字标签 + questionbox 环境）。
const DEFAULT_QUESTION_TPL: &str = "\\noindent\\textbf{第 __INDEX__ 题}\\hfill {\\small __TAGLINE__}\\par\\vspace{2pt}\n\\begin{questionbox}\n__STEM__\n\\end{questionbox}\n\\vspace{6pt}\n";

/// v0.31.0 内置答案模板：模板未提供 `% ==ANSWER==` 段时使用，输出与旧版逐字节一致。
const DEFAULT_ANSWER_TPL: &str =
    "\\noindent\\textbf{第 __INDEX__ 题}\\par\\vspace{2pt}\n__ANSWER__\n\\vspace{6pt}\n";

/// v0.31.0 模板切分结果：`% ==QUESTION==` / `% ==ANSWER==` 段（各以 `% ==END==` 收尾）
/// 抽出为题目/答案模板，其余行为骨架（文档级模板）。段标记行本身不进任何输出。
struct ParsedTemplate {
    skeleton: String,
    question_tpl: Option<String>,
    answer_tpl: Option<String>,
}

/// 按行切分模板。段标记必须独占一行（首尾允许空白）；`% ==END==` 只结束段，
/// 出现在段外的 `% ==END==` 按普通行保留。未闭合的段一直吃到文件末尾。
fn parse_template(tpl: &str) -> ParsedTemplate {
    #[derive(PartialEq)]
    enum Zone {
        Skeleton,
        Question,
        Answer,
    }
    let mut skeleton = String::new();
    let mut question_buf = String::new();
    let mut answer_buf = String::new();
    let mut zone = Zone::Skeleton;
    for line in tpl.lines() {
        let t = line.trim();
        if zone == Zone::Skeleton && t == "% ==QUESTION==" {
            // v0.36.4 段位置语义：% ==QUESTION== 段的内容是「每题模板」，而题目应
            // 渲染到段所在的位置——骨架里隐式插入 __QUESTIONS__ 锚点（原有显式
            // __QUESTIONS__ 的模板不重复插入）。此前无锚点时题目被兜底塞到
            // \end{document} 前，裸 \item 落在 enumerate 外，编译必崩。
            if !skeleton.contains("__QUESTIONS__") {
                skeleton.push_str("__QUESTIONS__\n");
            }
            zone = Zone::Question;
            continue;
        }
        if zone == Zone::Skeleton && t == "% ==ANSWER==" {
            if !skeleton.contains("__ANSWERS__") {
                skeleton.push_str("__ANSWERS__\n");
            }
            zone = Zone::Answer;
            continue;
        }
        if zone != Zone::Skeleton && t == "% ==END==" {
            zone = Zone::Skeleton;
            continue;
        }
        match zone {
            Zone::Skeleton => {
                skeleton.push_str(line);
                skeleton.push('\n');
            }
            Zone::Question => {
                question_buf.push_str(line);
                question_buf.push('\n');
            }
            Zone::Answer => {
                answer_buf.push_str(line);
                answer_buf.push('\n');
            }
        }
    }
    ParsedTemplate {
        skeleton,
        question_tpl: Some(question_buf).filter(|s| !s.trim().is_empty()),
        answer_tpl: Some(answer_buf).filter(|s| !s.trim().is_empty()),
    }
}

/// v0.31.0 通配符替换：按序文本替换；未识别的 `__XXX__` 原样保留——用户写错通配符
/// 能在编译出的 PDF 里直接看到，比静默吞掉好排查。注意保持「长键优先」无前缀冲突。
fn substitute(tpl: &str, vars: &[(&str, &str)]) -> String {
    let mut out = tpl.to_string();
    for (k, v) in vars {
        out = out.replace(k, v);
    }
    out
}

/// v0.31.0 模板通配符体检报告（模版管理 UI 展示用，Rust 侧单一事实来源）。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct WildcardReport {
    /// 模板中出现的文档级通配符（有序去重）
    pub doc_level: Vec<String>,
    /// 模板中出现的题目级通配符（有序去重）
    pub question_level: Vec<String>,
    /// 有 `% ==QUESTION==` 题目包裹段
    pub has_question_block: bool,
    /// 有 `% ==ANSWER==` 答案包裹段
    pub has_answer_block: bool,
    /// 骨架里有 `__QUESTIONS__` 位置标记
    pub has_questions_marker: bool,
    /// 骨架里有 `__ANSWERS__` 位置标记
    pub has_answers_marker: bool,
    /// 形如 __XXX__ 但未识别的通配符（可能写错，原样保留会进 PDF）
    pub unknown: Vec<String>,
}

const DOC_WILDCARDS: &[&str] = &[
    "__TITLE__",
    "__DATE__",
    "__COUNT__",
    "__TOTAL_SCORE__",
    "__QUESTIONS__",
    "__ANSWERS__",
];

const QUESTION_WILDCARDS: &[&str] = &[
    "__INDEX__",
    "__STEM__",
    "__ANSWER__",
    "__SCORE__",
    "__SCORE_LABEL__",
    "__QTYPE__",
    "__DIFFICULTY__",
    "__CHAPTER__",
    "__KNOWLEDGE__",
    "__SOURCE__",
    "__TAGLINE__",
];

/// 扫描模板，归类出现的通配符。段标记行里的题目级通配符也算题目级。
pub fn detect_wildcards(tpl: &str) -> WildcardReport {
    let mut r = WildcardReport::default();
    for w in DOC_WILDCARDS {
        if tpl.contains(w) && !r.doc_level.contains(&w.to_string()) {
            r.doc_level.push(w.to_string());
        }
    }
    for w in QUESTION_WILDCARDS {
        if tpl.contains(w) && !r.question_level.contains(&w.to_string()) {
            r.question_level.push(w.to_string());
        }
    }
    r.has_question_block = tpl.lines().any(|l| l.trim() == "% ==QUESTION==");
    r.has_answer_block = tpl.lines().any(|l| l.trim() == "% ==ANSWER==");
    // __QUESTIONS__/__ANSWERS__ 已计入 doc_level，是否「位置标记」看骨架（段外）是否出现
    let skel = parse_template(tpl).skeleton;
    r.has_questions_marker = skel.contains("__QUESTIONS__");
    r.has_answers_marker = skel.contains("__ANSWERS__");
    // 形如 __XXX__ 的 token：双下划线配对扫描
    let mut rest = tpl;
    while let Some(start) = rest.find("__") {
        let after = &rest[start + 2..];
        match after.find("__") {
            Some(end) if end > 0 && end <= 32 => {
                let token = &rest[start..start + 2 + end + 2];
                let known = DOC_WILDCARDS.contains(&token) || QUESTION_WILDCARDS.contains(&token);
                if !known && !r.unknown.contains(&token.to_string()) {
                    r.unknown.push(token.to_string());
                }
                rest = &after[end + 2..];
            }
            _ => break,
        }
    }
    r
}

/// 分值 f64 → 简洁字符串：5.0 → "5"，4.5 → "4.5"。
fn fmt_score(s: f64) -> String {
    if s.fract() == 0.0 && s.abs() < 1e15 {
        format!("{}", s as i64)
    } else {
        format!("{s}")
    }
}

/// 将题目正文拆为（题干部分, 答案部分）。按 "## 答案" 标题切分。
pub fn split_answer(body: &str) -> (String, String) {
    for marker in ["## 答案", "## 参考答案", "# 答案"] {
        if let Some(pos) = body.find(marker) {
            return (
                body[..pos].trim().to_string(),
                body[pos + marker.len()..].trim().to_string(),
            );
        }
    }
    (body.trim().to_string(), String::new())
}

/// GFM 警告去重标记（每类语法整份试卷只警告一次）。
#[derive(Default)]
struct GfmSeen {
    table: bool,
    strike: bool,
    task: bool,
    footnote: bool,
    autolink: bool,
}

/// 检测一行里的 GFM 语法（v0.46.0 能力矩阵对账：渲染✓ 导出✗ 的语法要警告）。
/// 表格分隔行（|---|---|）与表体行都算表格；只含表格分隔符的行才算分隔行。
fn check_gfm_line(line: &str, seen: &mut GfmSeen, warnings: &mut Vec<String>) {
    if !seen.table {
        let is_delim = line.contains('|')
            && line.contains('-')
            && line
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
        if line.starts_with('|') || is_delim {
            seen.table = true;
            warnings.push(
                "Markdown 表格（| … |）：导出暂不支持，已按普通文本输出（渲染预览正常；支持计划中）"
                    .to_string(),
            );
        }
    }
    if !seen.strike && line.contains("~~") {
        seen.strike = true;
        warnings
            .push("删除线（~~x~~）：导出暂不支持，原样输出（渲染预览正常；支持计划中）".to_string());
    }
    if !seen.task && (line.starts_with("- [") || line.starts_with("* [")) {
        seen.task = true;
        warnings.push(
            "任务列表（- [x]）：导出暂不支持，已按普通列表项输出（拟映射 $\\square$/$\\blacksquare$，计划中）"
                .to_string(),
        );
    }
    if !seen.footnote && line.contains("[^") {
        seen.footnote = true;
        warnings
            .push("脚注（[^1]）：导出暂不支持，原样输出（渲染预览正常；支持计划中）".to_string());
    }
    if !seen.autolink
        && (line.contains("<http://")
            || line.contains("<https://")
            || line.contains("http://")
            || line.contains("https://")
            || line.contains("www."))
    {
        seen.autolink = true;
        warnings
            .push("自动链接（URL）：导出暂不支持超链接，原样输出（渲染预览正常；支持计划中）".to_string());
    }
}

/// GFM 导出能力矩阵（v0.46.0，与前端 src/lib/qvMarkdown.ts 的渲染清单对账；
/// 改进方案 P1：「能预览但导出丢结构」的语法必须警告，不静默降级）：
/// | 语法            | 前端渲染 | 本导出器                               |
/// |----------------|---------|----------------------------------------|
/// | 表格 \| … \|    | ✓       | ✗ 警告 + 按普通文本输出（计划中）       |
/// | 删除线 ~~x~~    | ✓       | ✗ 警告 + 原样输出（计划中）            |
/// | 任务列表 - [x]  | ✓       | ✗ 警告 + 按普通列表项输出（拟映射 □/■） |
/// | 脚注 [^1]       | ✓       | ✗ 警告 + 原样输出（计划中）            |
/// | 自动链接 <url>  | ✓       | ✗ 警告 + 原样输出（计划中）            |
fn md_to_tex(
    md: &str,
    qdir: Option<&Path>,
    files_dir: Option<&Path>,
    img_prefix: &str,
    img_counter: &mut u32,
    warnings: &mut Vec<String>,
) -> Result<String> {
    let mut out = String::new();
    let mut in_tikz = false;
    let mut in_display_math = false;
    // GFM 警告去重（每类只报一次，避免上百行表格刷爆警告文件）
    let mut gfm_seen = GfmSeen::default();

    for line in md.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```tikz") {
            in_tikz = true;
            continue;
        }
        if trimmed.starts_with("```") {
            if in_tikz {
                in_tikz = false;
                continue;
            }
            // 其他代码块： verbatim
            out.push_str("\\begin{verbatim}\n");
            continue;
        }
        if in_tikz {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        // 源文直接写 \[ ... \] 的 display 公式：原样保留 + 单换行，并进入 display
        // 状态以跳过内部空行——否则文本分支的 "\n\n" 会把空行插进数学模式，
        // XeTeX 报 "Missing $ inserted" 整卷失败（测验五 l.227 即此因）
        if trimmed.starts_with("\\[") || trimmed.starts_with("\\]") {
            out.push_str(trimmed);
            out.push('\n');
            if trimmed.starts_with("\\[") {
                in_display_math = !trimmed.contains("\\]");
            } else {
                in_display_math = false;
            }
            continue;
        }
        if trimmed.starts_with("$$") {
            // v0.30.2 重写：v0.30.0 及之前闭合行输出 "$$\]"（多一个 $$，XeTeX 里
            // 等于又开一段 display math，配对全乱），单行 "$$...$$" 也只开不闭。
            let rest = trimmed
                .trim_start_matches("$$")
                .trim_end_matches("$$")
                .trim();
            let single_line = trimmed.len() > 4 && trimmed.ends_with("$$");
            if single_line {
                out.push_str("\\[");
                out.push_str(&sanitize_math(rest));
                out.push_str("\\]\n");
            } else if !in_display_math {
                out.push_str("\\[");
                if !rest.is_empty() {
                    out.push_str(&sanitize_math(rest));
                }
                out.push('\n');
                in_display_math = true;
            } else {
                if !rest.is_empty() {
                    out.push_str(&sanitize_math(rest));
                }
                out.push_str("\\]\n");
                in_display_math = false;
            }
            continue;
        }
        // 图片 ![alt](./img1.png)
        if trimmed.starts_with("![") {
            if let Some(start) = trimmed.find("](") {
                let src = trimmed[start + 2..]
                    .trim_end_matches(')')
                    .trim_end_matches('"');
                let fname = src.rsplit('/').next().unwrap_or(src);
                if let (Some(qd), Some(fd)) = (qdir, files_dir) {
                    let src_path = qd.join(src.trim_start_matches("./"));
                    let dst_name = format!("img{img_counter}_{fname}");
                    *img_counter += 1;
                    let _ = fs::copy(&src_path, fd.join(&dst_name));
                    out.push_str(&format!("\\begin{{center}}\\includegraphics[max width=0.8\\linewidth]{{{img_prefix}{dst_name}}}\\end{{center}}\n"));
                    continue;
                }
            }
        }
        // v0.46.0 GFM 能力矩阵对账：不支持语法的行记录警告（去重），不静默降级。
        // 注意在代码块/图片分支之后检测（ fenced 代码内容与图片地址不算 GFM 降级）。
        check_gfm_line(trimmed, &mut gfm_seen, warnings);
        if let Some(rest) = trimmed.strip_prefix("### ") {
            out.push_str(&format!("\\paragraph{{{}}}", inline_tex(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            out.push_str(&format!("\\subsection*{{{}}}", inline_tex(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            out.push_str(&format!("\\section*{{{}}}", inline_tex(rest)));
        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            out.push_str(&format!("\\item {}", inline_tex(trimmed[2..].trim())));
        } else if in_display_math {
            // v0.31.1 回归修复：display math（$$...$$）内部的空行必须跳过——
            // 旧版把空行原样写进 \[...\]，XeTeX 报 "Missing $ inserted" 整卷编译失败
            // （用户「数学分析测试三」l.41 即此因）。空行在数学模式里没有任何意义。
            if !trimmed.is_empty() {
                // display math 的正文行：整行都是公式，直接净化（全角标点 / CJK）。
                // 注意行尾只加单 \n——text 模式下的 "\n\n"（段间距）在这里就是空行，会炸数学环境
                out.push_str(&sanitize_math(&inline_tex(trimmed)));
                out.push('\n');
            }
        } else if trimmed.is_empty() {
            out.push_str("\n");
        } else {
            out.push_str(&inline_tex(trimmed));
            out.push_str("\n\n");
        }
    }
    // 兜底：$$ 未闭合（奇数个 $$）时自动补上 \]，不让一个手滑的 $ 废掉整卷编译
    if in_display_math {
        out.push_str("\\]\n");
    }
    Ok(out)
}

/// 行内格式：**粗体** → \textbf，*斜体* → \emph，行内 $...$ 原样保留。
fn inline_tex(s: &str) -> String {
    let mut t = s.to_string();
    // 简单处理加粗/斜体（不做嵌套解析，够用即可）
    let mut result = String::new();
    let mut chars = t.as_str();
    while let Some(pos) = chars.find("**") {
        result.push_str(&chars[..pos]);
        let rest = &chars[pos + 2..];
        if let Some(end) = rest.find("**") {
            result.push_str(&format!("\\textbf{{{}}}", &rest[..end]));
            chars = &rest[end + 2..];
        } else {
            result.push_str("**");
            chars = rest;
            break;
        }
    }
    result.push_str(chars);
    t = result;
    let mut result = String::new();
    let mut chars = t.as_str();
    while let Some(pos) = chars.find('*') {
        result.push_str(&chars[..pos]);
        let rest = &chars[pos + 1..];
        if let Some(end) = rest.find('*') {
            result.push_str(&format!("\\emph{{{}}}", &rest[..end]));
            chars = &rest[end + 1..];
        } else {
            result.push('*');
            chars = rest;
            break;
        }
    }
    result.push_str(chars);
    sanitize_inline_math(&result)
}

/// v0.30.2 数学段净化：lmroman 等数学字体没有全角标点 / CJK 字形，XeTeX 遇到就
/// "There is no 。 (U+3002) in font" + "Missing $ inserted" 整卷失败（No pages of output）。
/// 原则：Markdown/KaTeX 预览能显示的式子，导出 .tex 必须能编译。
/// - 全角标点 → 半角或等义 LaTeX 命令（，。；：（）＝＋ 等）
/// - 仍残留的中日韩字符（如"其中"）包进 \text{}，交给 xeCJK 排版
fn sanitize_math(s: &str) -> String {
    let mut t = s.to_string();
    const MAP: &[(&str, &str)] = &[
        ("，", ","),
        ("。", "."),
        ("；", ";"),
        ("：", ":"),
        ("、", ","),
        ("（", "("),
        ("）", ")"),
        ("？", "?"),
        ("！", "!"),
        ("［", "["),
        ("］", "]"),
        ("｛", "{"),
        ("｝", "}"),
        ("＜", "<"),
        ("＞", ">"),
        ("｜", "|"),
        ("＝", "="),
        ("＋", "+"),
        ("－", "-"),
        ("＊", "*"),
        ("／", "/"),
        ("％", "%"),
        ("＃", "#"),
        ("＆", "&"),
        ("＠", "@"),
        ("～", "\\sim "),
        ("×", "\\times "),
        ("÷", "\\div "),
        ("±", "\\pm "),
        ("≤", "\\le "),
        ("≥", "\\ge "),
        ("≠", "\\ne "),
        ("≈", "\\approx "),
        ("·", "\\cdot "),
        ("…", "\\ldots "),
        ("∈", "\\in "),
        ("⊂", "\\subset "),
        ("⊆", "\\subseteq "),
        ("∪", "\\cup "),
        ("∩", "\\cap "),
        ("∞", "\\infty "),
        ("∑", "\\sum "),
        ("∏", "\\prod "),
        ("∫", "\\int "),
        ("→", "\\to "),
        ("⇒", "\\Rightarrow "),
        ("∀", "\\forall "),
        ("∃", "\\exists "),
        ("°", "^\\circ "),
    ];
    for (a, b) in MAP {
        t = t.replace(a, b);
    }
    // CJK 字符（含全角Forms、CJK 标点如“”《》）连续段包进 \text{}
    let is_cjk = |c: char| {
        matches!(c,
            '\u{2E80}'..='\u{303F}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
    };
    let mut out = String::with_capacity(t.len() + 16);
    let mut cjk = String::new();
    for c in t.chars() {
        if is_cjk(c) {
            cjk.push(c);
        } else {
            if !cjk.is_empty() {
                out.push_str("\\text{");
                out.push_str(&cjk);
                out.push('}');
                cjk.clear();
            }
            out.push(c);
        }
    }
    if !cjk.is_empty() {
        out.push_str("\\text{");
        out.push_str(&cjk);
        out.push('}');
    }
    out
}

/// 对文本里的行内数学段应用 sanitize_math：优先识别 $$...$$（含混在文字行里的），
/// 再识别单 $...$（跳过 \$ 转义）；不配对的定界符原样保留。
fn sanitize_inline_math(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        // ① $$...$$（成对才处理，否则落到单 $ 逻辑）
        if let Some(p) = rest.find("$$") {
            let after = &rest[p + 2..];
            if let Some(e) = after.find("$$") {
                out.push_str(&rest[..p]);
                out.push_str("$$");
                out.push_str(&sanitize_math(&after[..e]));
                out.push_str("$$");
                rest = &after[e + 2..];
                continue;
            }
        }
        // ② 单 $...$
        if let Some(pos) = rest.find('$') {
            if pos > 0 && rest.as_bytes()[pos - 1] == b'\\' {
                out.push_str(&rest[..pos + 1]);
                rest = &rest[pos + 1..];
                continue;
            }
            out.push_str(&rest[..pos + 1]);
            let after = &rest[pos + 1..];
            match after.find('$') {
                Some(end) if end == 0 || after.as_bytes()[end - 1] != b'\\' => {
                    out.push_str(&sanitize_math(&after[..end]));
                    out.push('$');
                    rest = &after[end + 1..];
                }
                _ => {
                    out.push_str(after);
                    rest = "";
                }
            }
            continue;
        }
        out.push_str(rest);
        rest = "";
    }
    out
}

fn load_questions(db: &IndexDb, ids: &[String]) -> Result<Vec<QuestionRecord>> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(r) = db.get_question(id)? {
            out.push(r);
        }
    }
    Ok(out)
}

/// question 的磁盘目录（questions/<chapter>/<id>/ 或 questions/<id>/）。
fn question_disk_dir(vault: &Vault, relpath: &str) -> PathBuf {
    vault
        .questions_dir()
        .join(relpath)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or(vault.questions_dir())
}

/// 导出组卷为 .tex。返回 .tex 路径（PDF 由调用方在后台线程用 compile_tex_pdf 尽力编译）。
/// v0.29.0：out_dir 可指定落盘目录（None = 题库 vault 的 exams/）。
/// v0.30.0：template 为用户模板 .tex 全文；卷面分值取 exam.scores（与 question_ids 对齐）。
pub fn export_exam(
    vault: &Vault,
    exam_id: &str,
    mode: ExamMode,
    out_dir: Option<&Path>,
    template: Option<&str>,
    warnings: &mut Vec<String>,
) -> Result<PathBuf> {
    let db = vault.open_index()?;
    let exams = db.list_exams()?;
    let exam = exams
        .iter()
        .find(|e| e.id == exam_id)
        .with_context(|| format!("找不到组卷方案 {exam_id}"))?;
    export_named(
        vault,
        &exam.name,
        &exam.question_ids,
        mode,
        out_dir,
        template,
        &exam.scores,
        &exam.overrides,
        warnings,
    )
}

/// 直接用名字 + 题目列表导出（新建组卷后立即导出也走这里）。
/// out_dir：自定义落盘目录（v0.29.0，None = vault 的 exams/）。
/// template：用户模板 .tex 全文（v0.31.0，None = 内置 ctexart 模版）。文档级通配符
/// `__TITLE__`/`__DATE__`/`__COUNT__`/`__TOTAL_SCORE__`/`__QUESTIONS__`/`__ANSWERS__`；
/// `% ==QUESTION==`/`% ==ANSWER==` 段定义每题包裹代码（题目级通配符见 substitute 调用处）。
/// 旧模板（无段标记、无 `__QUESTIONS__`）完全兼容：题目按内置格式插入 `\end{document}` 之前。
/// scores：每题分值（空串 = 未设定），有值时优先于题目自带 score 写进题头。
/// warnings：GFM 能力矩阵对账的导出警告（v0.46.0，见 md_to_tex 顶部矩阵）；
/// 非空时会在试卷目录写一份 `<卷名>_导出警告.txt` 旁车文件，调用方也应展示给用户。
pub fn export_named(
    vault: &Vault,
    name: &str,
    question_ids: &[String],
    mode: ExamMode,
    out_dir: Option<&Path>,
    template: Option<&str>,
    scores: &[String],
    overrides: &std::collections::BTreeMap<String, String>,
    warnings: &mut Vec<String>,
) -> Result<PathBuf> {
    let db = vault.open_index()?;
    let records = load_questions(&db, question_ids)?;

    let safe_name: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let base_dir = out_dir
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| vault.exams_dir());
    // v0.30.0 目录结构：<base>/<安全卷名>/ 下放 .tex 与 <安全卷名>_files/，
    // PDF 由调用方编译进 <base>/<安全卷名>/output/
    let exam_dir = base_dir.join(&safe_name);
    fs::create_dir_all(&exam_dir)?;
    let files_dir = exam_dir.join(format!("{safe_name}_files"));
    fs::create_dir_all(&files_dir)?;
    let img_prefix = format!("{safe_name}_files/");

    // v0.31.0：先切模板，题目/答案按模板段（缺省用内置模板）逐题套用通配符。
    // 内置骨架与旧版逐字节一致（PREAMBLE 结尾自带 \n，故不再补换行）。
    let parsed = match template {
        Some(tpl) => parse_template(tpl),
        None => ParsedTemplate {
            skeleton: format!(
                "{PREAMBLE}\\begin{{document}}\n\\maketitle\n\n__QUESTIONS__\\end{{document}}\n"
            ),
            question_tpl: None,
            answer_tpl: None,
        },
    };
    let question_tpl = parsed
        .question_tpl
        .as_deref()
        .unwrap_or(DEFAULT_QUESTION_TPL);
    let answer_tpl = parsed.answer_tpl.as_deref().unwrap_or(DEFAULT_ANSWER_TPL);

    let mut img_counter = 0u32;
    let mut questions = String::new();
    let mut answers = String::new();
    let mut total_score = 0f64;
    let mut any_score = false;

    for (i, rec) in records.iter().enumerate() {
        // v0.30.2 本卷覆盖（试卷管理「编辑此题 → 仅保存到本卷」）：优先用覆盖正文，不回写题库
        let raw_body = overrides
            .get(&rec.doc.meta.id)
            .map(|s| s.as_str())
            .unwrap_or(&rec.doc.body);
        let (stem, answer) = split_answer(raw_body);
        let qdir = question_disk_dir(vault, &rec.relpath);
        let stem_tex = md_to_tex(
            &stem,
            Some(&qdir),
            Some(&files_dir),
            &img_prefix,
            &mut img_counter,
            warnings,
        )?;
        let ans_tex = if mode == ExamMode::WithAnswers && !answer.is_empty() {
            md_to_tex(
                &answer,
                Some(&qdir),
                Some(&files_dir),
                &img_prefix,
                &mut img_counter,
                warnings,
            )?
        } else {
            String::new()
        };
        let m = &rec.doc.meta;
        // v0.30.0 卷面分值（支持 "6+4" 小题细分）优先于题目自带 score
        let exam_score = scores.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
        let score_str: Option<String> = match exam_score {
            Some(s) => {
                if let Some(v) = score_total(s) {
                    total_score += v;
                    any_score = true;
                }
                Some(s.to_string())
            }
            None => m.score.map(|s| {
                total_score += s;
                any_score = true;
                fmt_score(s)
            }),
        };
        // 右侧小字标签（__TAGLINE__）：与旧版格式一致——题型　难度 x/5　N 分
        let mut tag = String::new();
        if let Some(t) = &m.qtype {
            tag.push_str(t);
        }
        if let Some(d) = m.difficulty {
            tag.push_str(&format!("　难度 {d}/5"));
        }
        if let Some(s) = &score_str {
            tag.push_str(&format!("　{s} 分"));
        }
        let index_str = (i + 1).to_string();
        let score_label = score_str
            .as_ref()
            .map(|s| format!("{s} 分"))
            .unwrap_or_default();
        let difficulty = m.difficulty.map(|d| format!("{d}/5")).unwrap_or_default();
        let knowledge = m.knowledge.join("、");
        // v0.31.0 题目级通配符（在 % ==QUESTION== / % ==ANSWER== 段内使用）：
        // __INDEX__ 题号 / __STEM__ 题干 / __ANSWER__ 本题答案（无答案或题目块内为空串）/
        // __SCORE__ 分值 / __SCORE_LABEL__ "N 分"（无分值时空串）/ __QTYPE__ 题型 /
        // __DIFFICULTY__ "x/5" / __CHAPTER__ 章节 / __KNOWLEDGE__ 知识点顿号连接 /
        // __SOURCE__ 来源 / __TAGLINE__ 旧版右侧小字标签整串
        let vars: [(&str, &str); 11] = [
            ("__INDEX__", &index_str),
            ("__STEM__", &stem_tex),
            ("__ANSWER__", &ans_tex),
            ("__SCORE_LABEL__", &score_label),
            ("__SCORE__", score_str.as_deref().unwrap_or("")),
            ("__QTYPE__", m.qtype.as_deref().unwrap_or("")),
            ("__DIFFICULTY__", &difficulty),
            ("__CHAPTER__", m.chapter.as_deref().unwrap_or("")),
            ("__KNOWLEDGE__", &knowledge),
            ("__SOURCE__", m.source.as_deref().unwrap_or("")),
            ("__TAGLINE__", &tag),
        ];
        questions.push_str(&substitute(question_tpl, &vars));
        if !ans_tex.is_empty() {
            answers.push_str(&substitute(answer_tpl, &vars));
        }
    }

    let now = chrono::Local::now();
    let date = format!("{} 年 {} 月 {} 日", now.year(), now.month(), now.day());
    let tex = build_document(
        &parsed,
        name,
        &date,
        records.len(),
        if any_score { Some(total_score) } else { None },
        &questions,
        &answers,
        mode,
    );

    let tex_path = exam_dir.join(format!("{safe_name}.tex"));
    fs::write(&tex_path, tex)?;

    // v0.46.0 GFM 能力矩阵对账：有导出警告时写旁车文件（渲染✓ 导出✗ 的语法不静默降级）
    if !warnings.is_empty() {
        let warn_path = exam_dir.join(format!("{safe_name}_导出警告.txt"));
        let mut content = String::from("本次导出的 Markdown 语法降级警告（前端渲染正常，LaTeX 导出暂不支持）：\n\n");
        for (i, w) in warnings.iter().enumerate() {
            content.push_str(&format!("{}. {}\n", i + 1, w));
        }
        let _ = fs::write(&warn_path, content);
    }

    Ok(tex_path)
}

/// v0.30.0 分值字符串求和："6+4"、"5、5"、"" 等 → 总分（解析不出返回 None）。
pub fn score_total(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let mut sum = 0f64;
    let mut any = false;
    for part in t.split(['+', '，', ',', '、', ' ', '/', '／']) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        sum += p.parse::<f64>().ok()?;
        any = true;
    }
    if any {
        Some(sum)
    } else {
        None
    }
}

/// v0.31.0 拼装最终 .tex。parsed 为切分后的模板（None = 内置 PREAMBLE 骨架，
/// 行为与旧版逐字节一致）。questions/answers 已由调用方按题目级模板渲染完毕。
///
/// 文档级通配符：`__TITLE__` 试卷名、`__DATE__` 导出日期（"2026 年 11 月 2 日"）、
/// `__COUNT__` 题数、`__TOTAL_SCORE__` 卷面总分（无分值时为空串）、
/// `__QUESTIONS__` 全部题目、`__ANSWERS__` 全部答案。
///
/// 位置规则：有 `__QUESTIONS__` 就地替换，否则按旧约定插到 `\end{document}` 之前
/// （找不到 `\end{document}` 就追加到文末并兜底补一个）；`__ANSWERS__` 同理。
/// 答案包装：模板声明了答案位置（`% ==ANSWER==` 段或 `__ANSWERS__`）时全权交给模板；
/// 否则沿用旧版「另起一页 + 参考答案标题」。
#[allow(clippy::too_many_arguments)]
fn build_document(
    parsed: &ParsedTemplate,
    title: &str,
    date: &str,
    count: usize,
    total_score: Option<f64>,
    questions: &str,
    answers: &str,
    mode: ExamMode,
) -> String {
    let has_answers_marker = parsed.answer_tpl.is_some() || parsed.skeleton.contains("__ANSWERS__");
    let answers_block = if mode == ExamMode::WithAnswers && !answers.is_empty() {
        if has_answers_marker {
            format!("{answers}\n")
        } else {
            format!("\\newpage\n\\section*{{参考答案}}\n\n{answers}\n")
        }
    } else {
        String::new()
    };

    let mut doc = parsed.skeleton.replace("__TITLE__", title);
    doc = doc
        .replace("__DATE__", date)
        .replace("__COUNT__", &count.to_string())
        .replace(
            "__TOTAL_SCORE__",
            &total_score.map(fmt_score).unwrap_or_default(),
        );

    // 用户模板骨架可能未定义 questionbox（内置题目模板依赖该环境），
    // 缺则补 tcolorbox + 环境定义；已定义则不重复注入（\newtcolorbox 重定义会报错）
    if !doc.contains("\\newtcolorbox{questionbox}")
        && !doc.contains("\\newenvironment{questionbox}")
    {
        const GUARD: &str = "\\makeatletter\n\\@ifundefined{newtcolorbox}{\\usepackage{tcolorbox}}{}\n\\@ifundefined{questionbox}{\\newtcolorbox{questionbox}{colback=blue!2!white,colframe=blue!40!black,boxrule=0.4pt,arc=1mm,left=6pt,right=6pt,top=4pt,bottom=4pt}}{}\n\\makeatother\n";
        match doc.find("\\begin{document}") {
            Some(pos) => doc.insert_str(pos, GUARD),
            None => match doc.find("\\documentclass") {
                Some(dc) => {
                    let nl = doc[dc..].find('\n').map(|i| dc + i + 1).unwrap_or(doc.len());
                    doc.insert_str(nl, GUARD);
                }
                None => doc.insert_str(0, GUARD),
            },
        }
    }

    if doc.contains("__QUESTIONS__") {
        doc = doc.replace("__QUESTIONS__", questions);
    } else {
        match doc.find("\\end{document}") {
            Some(pos) => doc.insert_str(pos, &format!("{questions}\n")),
            None => doc.push_str(&format!("{questions}\n")),
        }
    }

    // v0.36.2 兜底清扫：旧式模板把题目级通配符直接写在正文（没有 % ==QUESTION== 段）
    // 时，上面的替换不会碰它们，残留的 `__STEM__` 等含 `_`（文本模式非法字符），
    // XeTeX 直接报 Missing $ inserted 崩掉。这里用空值兜底保证始终可编译；
    // 想让正文里的通配符按每题展开，正确写法是把那部分挪进 % ==QUESTION== 段。
    for w in QUESTION_WILDCARDS {
        doc = doc.replace(w, "");
    }
    if !answers_block.is_empty() {
        if doc.contains("__ANSWERS__") {
            doc = doc.replace("__ANSWERS__", &answers_block);
        } else {
            match doc.find("\\end{document}") {
                Some(pos) => doc.insert_str(pos, &answers_block),
                None => doc.push_str(&answers_block),
            }
        }
    }
    // v0.36.6 清扫残留的 `__ANSWERS__`/`__QUESTIONS__` 锚点：模板声明了答案段但本次
    // 导出未勾选答案（或题目为空）时，上面的替换不会碰锚点，残留的 `__ANSWERS__`
    // 含 `_`（文本模式非法），XeTeX 直接 Missing $ inserted 崩掉。
    for w in DOC_WILDCARDS {
        doc = doc.replace(w, "");
    }
    if !doc.contains("\\end{document}") {
        doc.push_str("\\end{document}\n");
    }
    doc
}

/// v0.31.2 pdftoppm 把 PDF 转成 PNG 页图（供导出页内嵌预览与模板样张缩略图）。
/// 返回按页排序的 PNG 路径；pdftoppm 缺失或失败返回空 vec——预览尽力而为，不阻塞导出。
pub fn pdf_to_pngs(pdf: &Path, out_dir: &Path, dpi: u32, max_pages: usize) -> Vec<PathBuf> {
    if !pdf.exists() {
        return vec![];
    }
    let Some(bin) = crate::bins::find_bin("pdftoppm") else {
        return vec![];
    };
    fs::create_dir_all(out_dir).ok();
    let stem = pdf
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "page".into());
    let prefix = out_dir.join(&stem);
    let mut cmd = std::process::Command::new(&bin);
    cmd.arg("-png")
        .arg("-r")
        .arg(dpi.to_string())
        .arg(pdf)
        .arg(&prefix);
    if crate::tikz::run_with_timeout(&mut cmd, crate::tikz::COMPILE_TIMEOUT)
        .map(|o| o.status.success())
        != Some(true)
    {
        return vec![];
    }
    let mut pages: Vec<PathBuf> = fs::read_dir(out_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "png").unwrap_or(false))
        .collect();
    pages.sort();
    pages.truncate(max_pages);
    pages
}

/// v0.36.1 样张占位填充：编译样张前把模板里的通配符替换成安全的假数据。
/// 必须做——通配符本身含 `_`（LaTeX 数学模式专用字符），直接编译连 XeTeX 都过不去；
/// 替换后样张展示的正好是「填满假数据的卷面」，也是用户想预览的效果。
/// 未识别/写错的通配符保持原样：编译报错恰好暴露它（模板管理页会红色标出）。
pub fn template_sample_fill(tex: &str) -> String {
    let reps: [(&str, &str); 17] = [
        ("__TITLE__", "样张试卷"),
        ("__DATE__", "2026-01-01"),
        ("__COUNT__", "3"),
        ("__TOTAL_SCORE__", "100"),
        ("__QUESTIONS__", "\\begin{enumerate}\n\\item 样题题干 $x^2+y^2=1$，求 $x+y$ 的最大值。\n\\item 样题题干 $\\int_0^1 x\\,dx$。\n\\item 样题题干。\n\\end{enumerate}"),
        ("__ANSWERS__", "\\begin{enumerate}\n\\item 样张答案 $\\sqrt{2}$。\n\\item 样张答案 $\\frac{1}{2}$。\n\\item 样张答案。\n\\end{enumerate}"),
        ("__INDEX__", "1"),
        ("__STEM__", "样题题干 $x^2+y^2=1$，求 $x+y$ 的最大值。"),
        ("__ANSWER__", "样张答案 $\\sqrt{2}$。"),
        ("__SCORE__", "5"),
        ("__SCORE_LABEL__", "（5 分）"),
        ("__QTYPE__", "计算题"),
        ("__DIFFICULTY__", "3"),
        ("__CHAPTER__", "样例章节"),
        ("__KNOWLEDGE__", "样例知识点"),
        ("__SOURCE__", "样张来源"),
        ("__TAGLINE__", "计算题　难度 3/5　5 分"),
    ];
    let mut out = tex.to_string();
    for (w, v) in reps {
        out = out.replace(w, v);
    }
    out
}

/// v0.31.2 模板样张首页缩略图：生成 <模板目录>/preview.png（已存在则跳过）。
/// v0.37.0 随存储结构改到模板文件夹内（sample.pdf → preview.png）。
/// v0.38.7 返回是否成功：失败通常是环境里缺 pdftoppm（poppler），调用方据此提示。
pub fn template_preview_png(template_dir: &Path) -> bool {
    let pdf = template_dir.join("sample.pdf");
    let png = template_dir.join("preview.png");
    if png.exists() {
        return true;
    }
    if !pdf.exists() {
        return false;
    }
    let name = template_dir
        .file_name()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let tmp = std::env::temp_dir().join(format!("qv-tplprev-{}-{}", name, std::process::id()));
    fs::create_dir_all(&tmp).ok();
    let pages = pdf_to_pngs(&pdf, &tmp, 60, 1);
    if let Some(p) = pages.first() {
        let _ = fs::copy(p, &png);
    }
    let _ = fs::remove_dir_all(&tmp);
    png.exists()
}

// ---------- 模板文件夹布局（v0.37.0） ----------
// 每套模版单独一个文件夹：templates/<名>/main.tex（模板正文）、附属文件按原名
// 放在同文件夹（.cls/.sty/.bst）、sample.pdf（样张）与 preview.png（卡片截图）。
// 此前是平铺存储（<名>.tex / <名>.__aux__.<原名> / <名>.pdf / <名>.png），
// migrate_templates 在列表/导出时自动搬到新布局（幂等，同名不覆盖）。

/// 模板主文件路径：templates/<name>/main.tex。
pub fn template_main_tex(templates_dir: &Path, name: &str) -> std::path::PathBuf {
    templates_dir.join(name).join("main.tex")
}

/// 模板目录：templates/<name>/。
pub fn template_dir(templates_dir: &Path, name: &str) -> std::path::PathBuf {
    templates_dir.join(name)
}

/// v0.37.0 把旧版平铺存储的模版搬进各自文件夹。返回搬迁的模版数。
/// 幂等：已是文件夹布局（没有平铺 .tex）时什么都不做。
pub fn migrate_templates(templates_dir: &Path) -> usize {
    let mut migrated = 0;
    let Ok(rd) = fs::read_dir(templates_dir) else {
        return 0;
    };
    for e in rd.flatten() {
        let p = e.path();
        // 旧版主文件 templates/<stem>.tex（跳过文件夹与非 .tex 文件）
        if p.extension().map(|x| x != "tex").unwrap_or(true) || !p.is_file() {
            continue;
        }
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let dir = templates_dir.join(&*stem);
        if fs::create_dir_all(&dir).is_err() {
            continue;
        }
        if fs::rename(&p, dir.join("main.tex")).is_err() {
            continue;
        }
        // 样张与缩略图
        let _ = fs::rename(
            templates_dir.join(format!("{stem}.pdf")),
            dir.join("sample.pdf"),
        );
        let _ = fs::rename(
            templates_dir.join(format!("{stem}.png")),
            dir.join("preview.png"),
        );
        // 平铺附属文件 <stem>.__aux__.<原名> → 文件夹内 <原名>
        for (stored, orig) in template_aux_list(templates_dir, &stem) {
            let _ = fs::rename(&stored, dir.join(&orig));
        }
        migrated += 1;
    }
    migrated
}

/// v0.36.0 模板附属文件（自定义文档类 .cls / .sty / .bst）：
/// 随模版存在其文件夹内（templates/<名>/），按原名存放（同名覆盖），删除模板时
/// 随文件夹一并清理；编译样张 / 导出试卷时由 stage_template_aux 按原名展开到
/// 工作目录，tectonic 才能找到 \documentclass。
pub const TEMPLATE_AUX_EXT: [&str; 3] = ["cls", "sty", "bst"];

/// 兼容旧版平铺存储名（迁移用）：`<stem>.__aux__.<原名>`。
pub fn template_aux_store_name(stem: &str, orig_file_name: &str) -> String {
    format!("{stem}.__aux__.{orig_file_name}")
}

/// 列出**旧版平铺存储**中模板 stem 的附属文件：[(存储路径, 原名)]。仅迁移时使用；
/// 新布局下列附属文件直接用 template_aux_list_dir(template_dir)。
pub fn template_aux_list(templates_dir: &Path, stem: &str) -> Vec<(std::path::PathBuf, String)> {
    let prefix = format!("{stem}.__aux__.");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(templates_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let Some(fname) = p.file_name().map(|s| s.to_string_lossy().to_string()) else {
                continue;
            };
            if let Some(orig) = fname.strip_prefix(&prefix) {
                out.push((p, orig.to_string()));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// 列出模板文件夹内的附属文件：[(路径, 原名)]（白名单扩展名，按原名排序）。
pub fn template_aux_list_dir(template_dir: &Path) -> Vec<(std::path::PathBuf, String)> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(template_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().map(|s| s.to_string_lossy().to_string()) else {
                continue;
            };
            let ok = p
                .extension()
                .map(|x| TEMPLATE_AUX_EXT.iter().any(|e| x == *e))
                .unwrap_or(false);
            if ok {
                out.push((p, fname));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// 把模板文件夹内的附属文件按原名拷贝进 dest_dir（已存在则覆盖）。
/// 返回展开的原名列表。样张编译与试卷导出共用。
pub fn stage_template_aux(template_dir: &Path, dest_dir: &Path) -> Result<Vec<String>> {
    fs::create_dir_all(dest_dir)?;
    let mut out = Vec::new();
    for (stored, orig) in template_aux_list_dir(template_dir) {
        fs::copy(&stored, dest_dir.join(&orig))
            .with_context(|| format!("展开模板附属文件 {orig} 失败"))?;
        out.push(orig);
    }
    Ok(out)
}

/// v0.31.2 PDF 页图（base64 PNG，按页序），供导出页内嵌预览；最多 max_pages 页。
pub fn pdf_pages_base64(pdf: &Path, dpi: u32, max_pages: usize) -> Vec<String> {
    use base64::Engine;
    let tag = pdf
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let tmp = std::env::temp_dir().join(format!("qv-pdfprev-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).ok();
    let pages = pdf_to_pngs(pdf, &tmp, dpi, max_pages);
    let mut out = Vec::new();
    for p in pages {
        if let Ok(bytes) = fs::read(&p) {
            out.push(base64::engine::general_purpose::STANDARD.encode(bytes));
        }
    }
    let _ = fs::remove_dir_all(&tmp);
    out
}

/// v0.31.2 读导出产物 .tex 源码（校验扩展名，防误传其他文件）。
pub fn read_tex_source(path: &Path) -> Result<String> {
    if path.extension().map(|x| x != "tex").unwrap_or(true) {
        anyhow::bail!("只允许读取 .tex 文件");
    }
    Ok(fs::read_to_string(path)?)
}

/// v0.31.3 导出页可编辑源码：写回 .tex（校验扩展名；父目录不存在则创建——「另存为」可能选到新目录）。
pub fn write_tex_source(path: &Path, content: &str) -> Result<()> {
    if path.extension().map(|x| x != "tex").unwrap_or(true) {
        anyhow::bail!("只允许写入 .tex 文件");
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, content)?;
    Ok(())
}

/// v0.30.0 PDF 编译结果（前端事件展示用）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct CompileReport {
    pub ok: bool,
    pub message: String,
    /// 编译产物 PDF 路径（成功时）
    pub pdf_path: Option<String>,
    /// 完整编译输出（含超时前日志）；仅写诊断文件，不随事件序列化大段文本。
    #[serde(skip)]
    pub log: String,
}

/// 把一次模版样张编译的完整输出保存到 templates/<名>/compile.log。
/// 成功也覆盖写入，避免旧失败日志被误当成最近一次结果。
pub fn write_template_compile_log(
    template_dir: &Path,
    template_name: &str,
    report: &CompileReport,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(template_dir)?;
    let path = template_dir.join("compile.log");
    let text = format!(
        "QuestionVault 模版样张编译日志\n模版：{}\n结果：{}\n\n{}",
        template_name, report.message, report.log
    );
    fs::write(&path, text)?;
    Ok(path)
}

/// 模版样张首次编译需下载 ctex、自定义文档类依赖及字体，冷缓存可能远超 60 秒。
/// 仅样张使用 10 分钟；普通试卷导出与手动编译仍走 COMPILE_TIMEOUT。
pub const TEMPLATE_COMPILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// 尽力编译 PDF（tectonic 可用才编译；失败/超时都不影响 .tex 交付）。
/// 由调用方放到后台线程执行，避免在 vault 全局锁内冻结整个应用。
/// macOS 打包 App 不继承 shell PATH，必须显式定位（Homebrew 在 /opt/homebrew/bin）。
pub fn compile_tex_pdf(tex_path: &std::path::Path, out_dir: &std::path::Path) -> CompileReport {
    compile_tex_pdf_with_timeout(tex_path, out_dir, crate::tikz::COMPILE_TIMEOUT)
}

/// 模版样张专用：允许首次运行完成宏包下载；后续编译会自动命中同一份缓存。
pub fn compile_template_pdf(
    tex_path: &std::path::Path,
    out_dir: &std::path::Path,
) -> CompileReport {
    compile_tex_pdf_with_timeout(tex_path, out_dir, TEMPLATE_COMPILE_TIMEOUT)
}

fn compile_tex_pdf_with_timeout(
    tex_path: &std::path::Path,
    out_dir: &std::path::Path,
    timeout: std::time::Duration,
) -> CompileReport {
    let Some(tectonic) = crate::bins::find_bin("tectonic") else {
        let message = "未找到 tectonic：PDF 未编译。请在终端执行 brew install tectonic 后重试（.tex 已照常生成）".to_string();
        return CompileReport {
            ok: false,
            log: message.clone(),
            message,
            pdf_path: None,
        };
    };
    fs::create_dir_all(out_dir).ok();
    let mut cmd = std::process::Command::new(&tectonic);
    cmd.arg(tex_path).arg("--outdir").arg(out_dir);
    let Some(run) = crate::tikz::run_with_timeout_detailed(&mut cmd, timeout) else {
        let message = "无法启动或等待 tectonic 进程；请检查安装与执行权限".to_string();
        return CompileReport {
            ok: false,
            log: message.clone(),
            message,
            pdf_path: None,
        };
    };

    let mut log = format!(
        "命令：{} {} --outdir {}\n\n===== stdout =====\n{}\n===== stderr =====\n{}",
        tectonic.display(),
        tex_path.display(),
        out_dir.display(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    if run.timed_out {
        let message = format!(
            "PDF 编译超时（{} 秒），已中止（.tex 不受影响）；首次编译需下载宏包，请检查网络后重试，已下载内容会进入缓存",
            timeout.as_secs()
        );
        log.push_str(&format!("\n===== QuestionVault =====\n{message}\n"));
        return CompileReport {
            ok: false,
            message,
            pdf_path: None,
            log,
        };
    }

    let succeeded = run.status.as_ref().map(|s| s.success()).unwrap_or(false);
    if succeeded {
        let pdf = tex_path
            .file_stem()
            .map(|s| out_dir.join(format!("{}.pdf", s.to_string_lossy())))
            .filter(|p| p.exists());
        CompileReport {
            ok: pdf.is_some(),
            message: if pdf.is_some() {
                "PDF 编译完成".into()
            } else {
                "tectonic 退出码为 0 但未找到 PDF 产物".into()
            },
            pdf_path: pdf.map(|p| p.to_string_lossy().to_string()),
            log,
        }
    } else {
        let source = if run.stderr.is_empty() {
            &run.stdout
        } else {
            &run.stderr
        };
        let tail = String::from_utf8_lossy(source);
        let tail: String = tail
            .chars()
            .rev()
            .take(400)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        CompileReport {
            ok: false,
            message: format!("PDF 编译失败：{}", tail.trim()),
            pdf_path: None,
            log,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{today, ExamSpec, QuestionDoc, QuestionMeta};

    fn doc(body: &str) -> QuestionDoc {
        QuestionDoc {
            meta: QuestionMeta {
                id: "x".into(),
                ..Default::default()
            },
            body: body.into(),
        }
    }

    #[test]
    fn split_answer_finds_marker() {
        let (stem, ans) = split_answer("题干内容\n\n## 答案\n\n由题意……");
        assert_eq!(stem, "题干内容");
        assert_eq!(ans, "由题意……");
        let (stem, ans) = split_answer("没有答案的题");
        assert_eq!(stem, "没有答案的题");
        assert!(ans.is_empty());
    }

    #[test]
    fn md_to_tex_tikz_passthrough() {
        let mut n = 0;
        let tex = md_to_tex(
            "求下图面积。\n\n```tikz\n\\draw (0,0)--(1,1);\n```\n\n**重点**：注意单位。",
            None,
            None,
            "",
            &mut n,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(tex.contains("\\draw (0,0)--(1,1);"));
        assert!(tex.contains("\\textbf{重点}"));
    }

    #[test]
    fn template_folder_layout_list_and_stage() {
        // v0.37.0 文件夹布局：templates/<名>/main.tex，附属文件按原名放同文件夹
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let tdir = dir.join("mytpl");
        fs::create_dir_all(&tdir).unwrap();
        fs::write(tdir.join("main.tex"), "\\documentclass{mycls}").unwrap();
        fs::write(tdir.join("mycls.cls"), "cls").unwrap();
        fs::write(tdir.join("myrefs.bst"), "bst").unwrap();
        // 白名单外的扩展名不会被列出
        fs::write(tdir.join("main.pdf"), "pdf").unwrap();
        // 其它模板的附属文件不串
        let odir = dir.join("other");
        fs::create_dir_all(&odir).unwrap();
        fs::write(odir.join("other.cls"), "x").unwrap();

        assert_eq!(template_main_tex(dir, "mytpl"), tdir.join("main.tex"));
        let aux = template_aux_list_dir(&tdir);
        assert_eq!(
            aux.iter().map(|(_, o)| o.as_str()).collect::<Vec<_>>(),
            vec!["mycls.cls", "myrefs.bst"]
        );

        let dest = tmp.path().join("out");
        let staged = stage_template_aux(&tdir, &dest).unwrap();
        assert_eq!(staged.len(), 2);
        assert_eq!(fs::read_to_string(dest.join("mycls.cls")).unwrap(), "cls");
        assert_eq!(fs::read_to_string(dest.join("myrefs.bst")).unwrap(), "bst");
        assert!(!dest.join("other.cls").exists());
        // 重复展开覆盖不报错
        stage_template_aux(&tdir, &dest).unwrap();
    }

    #[test]
    fn migrate_templates_moves_flat_storage_into_folders() {
        // 旧版平铺：<名>.tex / <名>.pdf / <名>.png / <名>.__aux__.<原名>
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("quiz.tex"), "tex").unwrap();
        fs::write(dir.join("quiz.pdf"), "pdf").unwrap();
        fs::write(dir.join("quiz.png"), "png").unwrap();
        fs::write(dir.join(template_aux_store_name("quiz", "quiz.cls")), "cls").unwrap();
        fs::write(dir.join("final.tex"), "tex2").unwrap();

        assert_eq!(migrate_templates(dir), 2);
        // 幂等：再迁一次什么都不做
        assert_eq!(migrate_templates(dir), 0);

        let qdir = dir.join("quiz");
        assert_eq!(fs::read_to_string(qdir.join("main.tex")).unwrap(), "tex");
        assert_eq!(fs::read_to_string(qdir.join("sample.pdf")).unwrap(), "pdf");
        assert_eq!(fs::read_to_string(qdir.join("preview.png")).unwrap(), "png");
        assert_eq!(fs::read_to_string(qdir.join("quiz.cls")).unwrap(), "cls");
        // 平铺文件已搬走
        assert!(!dir.join("quiz.tex").exists());
        assert!(dir.join("final").join("main.tex").exists());
        // 附属文件列出走文件夹版
        assert_eq!(template_aux_list_dir(&qdir).len(), 1);
    }

    #[test]
    fn build_document_sweeps_leftover_question_wildcards() {
        // 旧式模板：题目级通配符直接写在正文、无 % ==QUESTION== 段——
        // 必须兜底清扫（`_` 文本模式非法，否则 XeTeX Missing $ inserted）
        let parsed = parse_template(
            "\\documentclass{ctexart}\n\\begin{document}\n\\section*{__QTYPE__ （共 __SCORE__ 分）}\n\\begin{enumerate}\n\\item (__SCORE_LABEL__) __STEM__\n\\end{enumerate}\n\\end{document}\n",
        );
        let doc = build_document(
            &parsed,
            "测试卷",
            "2026-11-06",
            2,
            Some(10.0),
            "\\item 第一题\n\\item 第二题",
            "",
            ExamMode::QuestionsOnly,
        );
        for w in QUESTION_WILDCARDS {
            assert!(!doc.contains(w), "最终文档仍残留 {w}");
        }
        // 文档级替换与题目插入不受影响
        assert!(doc.contains("\\section*{ （共  分）}"));
        assert!(doc.contains("\\item 第一题"));
        assert!(doc.contains("__TITLE__") == false || doc.contains("测试卷"));
    }

    #[test]
    fn build_document_sweeps_leftover_doc_markers() {
        // v0.36.6：模板声明了 % ==ANSWER== 段但本次导出未勾选答案时，骨架里的
        // __ANSWERS__ 锚点不能被替换、必须兜底清扫（`_` 文本模式非法，否则 XeTeX 崩）
        let parsed = parse_template(
            "\\begin{document}\n\\begin{enumerate}\n% ==QUESTION==\n\\item __STEM__\n% ==END==\n\\end{enumerate}\n% ==ANSWER==\n\\item __INDEX__. __ANSWER__\n% ==END==\n\\end{document}\n",
        );
        let doc = build_document(
            &parsed,
            "测试卷",
            "2026-11-07",
            1,
            None,
            "\\item 第一题",
            "",
            ExamMode::QuestionsOnly,
        );
        for w in DOC_WILDCARDS {
            assert!(!doc.contains(w), "最终文档仍残留 {w}");
        }
        assert!(doc.contains("\\item 第一题"));

        // 带答案导出时锚点正常替换、清扫是无害空操作
        let doc2 = build_document(
            &parsed,
            "测试卷",
            "2026-11-07",
            1,
            None,
            "\\item 第一题",
            "\\item 1. 答案",
            ExamMode::WithAnswers,
        );
        assert!(doc2.contains("\\item 1. 答案"));
        for w in DOC_WILDCARDS {
            assert!(!doc2.contains(w), "最终文档仍残留 {w}");
        }
    }

    #[test]
    fn parse_template_anchors_question_segment_in_place() {
        // v0.36.4：% ==QUESTION== 段所在位置应隐式成为 __QUESTIONS__ 锚点
        let p = parse_template(
            "\\begin{document}\n\\begin{enumerate}\n% ==QUESTION==\n\\item __STEM__\n% ==END==\n\\end{enumerate}\n\\end{document}\n",
        );
        assert_eq!(p.question_tpl.as_deref().unwrap(), "\\item __STEM__\n");
        // 题目渲染结果会落在段的位置（enumerate 内），而不是 \end{document} 前
        let pos_anchor = p.skeleton.find("__QUESTIONS__").unwrap();
        let pos_enum_open = p.skeleton.find("\\begin{enumerate}").unwrap();
        let pos_enum_close = p.skeleton.find("\\end{enumerate}").unwrap();
        assert!(
            pos_anchor > pos_enum_open && pos_anchor < pos_enum_close,
            "锚点应在 enumerate 内"
        );
        // 段标记行本身不再残留
        assert!(!p.skeleton.contains("% ==QUESTION=="));

        // 已有显式 __QUESTIONS__ 的模板不重复插锚点
        let p2 = parse_template("__QUESTIONS__\n% ==QUESTION==\nX\n% ==END==\n");
        assert_eq!(p2.skeleton.matches("__QUESTIONS__").count(), 1);
    }

    #[test]
    fn template_sample_fill_replaces_all_known_wildcards() {
        let tpl = "\\title{__TITLE__}\\date{__DATE__}\\section{__QTYPE__ （共 __SCORE__ 分）}\n\\item (__SCORE_LABEL__) __STEM__\n__TAGLINE__ __CHAPTER__ __KNOWLEDGE__ __SOURCE__ __DIFFICULTY__ __INDEX__ __ANSWER__ __COUNT__ __TOTAL_SCORE__\n__QUESTIONS__\n__ANSWERS__";
        let filled = template_sample_fill(tpl);
        for w in DOC_WILDCARDS.iter().chain(QUESTION_WILDCARDS.iter()) {
            assert!(!filled.contains(w), "样张填充后仍残留 {w}");
        }
        // 假数据已就位
        assert!(filled.contains("样张试卷"));
        assert!(filled.contains("（5 分）"));
        // 普通 LaTeX 内容不受影响
        let plain = "\\title{Hello}\\begin{document}$x^2$\\end{document}";
        assert_eq!(template_sample_fill(plain), plain);
    }

    #[test]
    fn template_compile_timeout_allows_cold_cache_downloads() {
        assert_eq!(TEMPLATE_COMPILE_TIMEOUT.as_secs(), 600);
        assert!(TEMPLATE_COMPILE_TIMEOUT > crate::tikz::COMPILE_TIMEOUT);
    }

    #[test]
    fn template_compile_log_is_written_with_full_failure_output() {
        let tmp = tempfile::tempdir().unwrap();
        let report = CompileReport {
            ok: false,
            message: "PDF 编译超时（600 秒）".into(),
            pdf_path: None,
            log: "===== stderr =====\nnote: downloading ctex.sty\nfontconfig detail".into(),
        };
        let path = write_template_compile_log(tmp.path(), "CAU-exam-template", &report).unwrap();
        assert_eq!(path, tmp.path().join("compile.log"));
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("CAU-exam-template"));
        assert!(text.contains("PDF 编译超时（600 秒）"));
        assert!(text.contains("downloading ctex.sty"));
        assert!(text.contains("fontconfig detail"));
    }

    #[test]
    fn export_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = Vault::create(&tmp.path().join("v")).unwrap();
        // 建一道题并索引
        let qdir = vault.questions_dir().join("测试").join("q1");
        fs::create_dir_all(&qdir).unwrap();
        fs::write(qdir.join("question.md"),
            "---\nid: q1\ntype: 计算题\nchapter: 测试\ndifficulty: 3\n---\n\n求 $1+1$。\n\n## 答案\n\n2\n").unwrap();
        vault.scan().unwrap();
        let db = vault.open_index().unwrap();
        db.save_exam(&ExamSpec {
            id: "e1".into(),
            name: "测试卷".into(),
            question_ids: vec!["q1".into()],
            created: today(),
            scores: vec!["6+4".into()],
            out_dir: None,
            overrides: Default::default(),
            template: None,
        })
        .unwrap();
        let tex = export_exam(&vault, "e1", ExamMode::WithAnswers, None, None, &mut Vec::new()).unwrap();
        let text = fs::read_to_string(&tex).unwrap();
        assert!(text.contains("ctexart"));
        // v0.30.0：卷面分值（含小题细分）写进题头
        assert!(text.contains("6+4 分"));
        assert!(text.contains("参考答案"));
        assert!(text.contains("2"));
        // 题目模式不含答案
        let tex2 = export_exam(&vault, "e1", ExamMode::QuestionsOnly, None, None, &mut Vec::new()).unwrap();
        let text2 = fs::read_to_string(&tex2).unwrap();
        assert!(!text2.contains("参考答案"));
    }

    #[test]
    fn score_total_parses_subscores() {
        assert_eq!(score_total("6+4"), Some(10.0));
        assert_eq!(score_total("5、5"), Some(10.0));
        assert_eq!(score_total(" 8 "), Some(8.0));
        assert_eq!(score_total(""), None);
        assert_eq!(score_total("abc"), None);
    }

    #[test]
    fn display_math_delimiters_balanced() {
        // v0.30.2 回归：独占一行的 $$ 开/闭，闭合行不再多出 $$（v0.30.0 输出 "$$\]"，
        // XeTeX 里等于又开一段 display math，配对全乱）
        let mut n = 0;
        let tex = md_to_tex(
            "先列式：\n\n$$\nf(x)=x^2\n$$\n\n完毕",
            None,
            None,
            "",
            &mut n,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(tex.contains("\\[\nf(x)=x^2"), "实际输出：{tex}");
        assert!(tex.contains("\\]"), "实际输出：{tex}");
        assert!(!tex.contains("$$"), "实际输出：{tex}");
        // 独占一行的单行 $$...$$：成对输出
        let tex2 = md_to_tex("$$a+b$$", None, None, "", &mut n, &mut Vec::new()).unwrap();
        assert!(tex2.contains("\\[a+b\\]"), "实际输出：{tex2}");
    }

    #[test]
    fn blank_lines_inside_display_math_are_dropped() {
        // v0.31.1 回归（用户「数学分析测试三」l.41 编译失败）：$$ 块内的空行会原样进
        // \[...\]，XeTeX "Missing $ inserted" 整卷失败。空行应被丢弃。
        let mut n = 0;
        let tex = md_to_tex(
            "讨论：\n\n$$\n\nf(x,y)=x^2;\n\n$$\n\n(2) $g(x)$",
            None,
            None,
            "",
            &mut n,
            &mut Vec::new(),
        )
        .unwrap();
        let open = tex.find("\\[").unwrap();
        let close = tex.find("\\]").unwrap();
        let body = &tex[open..close];
        assert!(!body.contains("\n\n"), "数学块内不应有空行，实际：{body:?}");
        assert!(body.contains("f(x,y)=x^2;"));
        // 数学块外的空行不受影响
        assert!(tex.contains("(2) $g(x)$"));
    }

    #[test]
    fn literal_display_brackets_keep_single_newline() {
        // 源文直接写 \[ ... \]（非 $$）：文本分支的 "\n\n" 曾把空行插进数学模式
        // （测验五 l.227 "Missing $ inserted"）。字面 \[ / \] 行应单换行且内部空行丢弃。
        let mut n = 0;
        let tex = md_to_tex(
            "设：\n\\[\n\nx=a\\cos t,\n\n\\]\n其中 $a>0$",
            None,
            None,
            "",
            &mut n,
            &mut Vec::new(),
        )
        .unwrap();
        let open = tex.find("\\[").unwrap();
        let close = tex.find("\\]").unwrap();
        let body = &tex[open..close];
        assert!(!body.contains("\n\n"), "字面 display 内不应有空行，实际：{body:?}");
        assert!(body.contains("x=a\\cos t,"));
        assert!(tex.contains("其中 $a>0$"));
    }

    #[test]
    fn missing_questionbox_env_is_injected() {
        // 用户模板骨架未定义 questionbox 时自动补定义（否则 XeTeX 未定义环境致命）
        let p = parse_template("\\documentclass{article}\n\\usepackage{tcolorbox}\n\\begin{document}\n__QUESTIONS__\n\\end{document}\n");
        let doc = build_document(&p, "T", "D", 1, None, "\\begin{questionbox}x\\end{questionbox}", "", ExamMode::QuestionsOnly);
        assert!(doc.contains("\\@ifundefined{questionbox}"));
        // 已定义则不重复注入
        let p2 = parse_template("\\documentclass{article}\n\\newtcolorbox{questionbox}{}\n\\begin{document}\n__QUESTIONS__\n\\end{document}\n");
        let doc2 = build_document(&p2, "T", "D", 1, None, "Q", "", ExamMode::QuestionsOnly);
        assert!(!doc2.contains("\\@ifundefined{questionbox}"));
    }

    #[test]
    fn unclosed_display_math_is_closed_defensively() {
        // 奇数个 $$：自动补 \]，不让一个手滑的 $ 废掉整卷
        let mut n = 0;
        let tex = md_to_tex("$$\nf(x)=1", None, None, "", &mut n, &mut Vec::new()).unwrap();
        assert!(tex.contains("\\["));
        assert!(tex.contains("\\]"), "未闭合 $$ 应自动收尾，实际：{tex}");
        let mut n2 = 0;
        let tex2 = md_to_tex("$$\nf(x)=1\n$$\n\n完毕", None, None, "", &mut n2, &mut Vec::new()).unwrap();
        // 正常闭合不受影响，且只闭合一次
        assert_eq!(tex2.matches("\\]").count(), 1, "实际：{tex2}");
        assert!(tex2.contains("完毕"));
    }

    #[test]
    fn gfm_unsupported_syntaxes_warn() {
        // v0.46.0 GFM 能力矩阵对账：表格/删除线/任务列表/脚注/自动链接要各报一次警告（去重），
        // 不静默降级；普通题目不受影响、无警告。
        let mut warnings = Vec::new();
        let mut n = 0;
        let tex = md_to_tex(
            "| a | b |\n|---|---|\n| 1 | 2 |\n\n~~删除~~ 与 [^1] 见 https://example.com\n\n- [x] 完成任务",
            None,
            None,
            "",
            &mut n,
            &mut warnings,
        )
        .unwrap();
        assert_eq!(warnings.len(), 5, "五类 GFM 语法各报一次，实际：{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("表格")));
        assert!(warnings.iter().any(|w| w.contains("删除线")));
        assert!(warnings.iter().any(|w| w.contains("任务列表")));
        assert!(warnings.iter().any(|w| w.contains("脚注")));
        assert!(warnings.iter().any(|w| w.contains("自动链接")));
        assert!(tex.contains("1 | 2"), "表格按普通文本输出：{tex}");

        // 去重：再来一行表格不重复警告
        let mut warnings2 = Vec::new();
        let mut n2 = 0;
        md_to_tex("| a |\n| 1 |", None, None, "", &mut n2, &mut warnings2).unwrap();
        assert_eq!(warnings2.len(), 1, "同类语法只报一次：{warnings2:?}");

        // 纯数学/普通文本：零警告
        let mut warnings3 = Vec::new();
        let mut n3 = 0;
        md_to_tex("设 $x^2$ 则\n\n$$\ny=1\n$$", None, None, "", &mut n3, &mut warnings3).unwrap();
        assert!(warnings3.is_empty(), "普通题目不应有警告：{warnings3:?}");
    }

    #[test]
    fn write_tex_source_roundtrip_and_guards() {
        let tmp = std::env::temp_dir().join(format!(
            "qv-write-tex-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        // 父目录不存在时自动创建（「另存为」可能选到新位置）
        let f = tmp.join("nested").join("out.tex");
        write_tex_source(&f, "\\documentclass{ctexart}\n你好\n").unwrap();
        assert_eq!(
            read_tex_source(&f).unwrap(),
            "\\documentclass{ctexart}\n你好\n"
        );
        // 覆盖写
        write_tex_source(&f, "x").unwrap();
        assert_eq!(read_tex_source(&f).unwrap(), "x");
        // 扩展名校验：非 .tex 拒绝
        assert!(write_tex_source(&tmp.join("out.txt"), "x").is_err());
        assert!(write_tex_source(&tmp.join("noext"), "x").is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cjk_punct_in_math_is_sanitized() {
        // v0.30.2 回归：全角标点 / CJK 在数学模式里会让 lmroman 缺字形、整卷编译失败。
        // 三种场景：独占行的 $$ 块、混在文字行里的 $$...$$、行内 $...$
        let mut n = 0;
        let tex = md_to_tex(
            "设：\n\n$$\nf(x,y)=x^2；\n$$\n\n求 $$g(x)＝1，y＝2。$$ 与 $x＝1，y＝2$",
            None,
            None,
            "",
            &mut n,
            &mut Vec::new(),
        )
        .unwrap();
        for bad in ['；', '。', '，', '＝'] {
            assert!(!tex.contains(bad), "仍含 {bad}，实际输出：{tex}");
        }
        assert!(tex.contains("x^2;"), "实际输出：{tex}");
        assert!(tex.contains("$$g(x)=1,y=2.$$"), "实际输出：{tex}");
        assert!(tex.contains("$x=1,y=2$"), "实际输出：{tex}");
    }

    /// 内置骨架（template=None 走的路径），与生产代码一致
    fn builtin_parsed() -> ParsedTemplate {
        ParsedTemplate {
            skeleton: format!(
                "{PREAMBLE}\\begin{{document}}\n\\maketitle\n\n__QUESTIONS__\\end{{document}}\n"
            ),
            question_tpl: None,
            answer_tpl: None,
        }
    }

    #[test]
    fn build_document_with_template() {
        // 旧式模板：无段标记、无 __QUESTIONS__ → 题目插到 \end{document} 之前
        let tpl = "\\documentclass{ctexart}\n\\title{__TITLE__}\n\\begin{document}\n\\maketitle\n\\end{document}\n";
        let p = parse_template(tpl);
        let doc = build_document(
            &p,
            "期中卷",
            "D",
            1,
            Some(10.0),
            "BODY",
            "",
            ExamMode::QuestionsOnly,
        );
        assert!(doc.contains("\\title{期中卷}"));
        let body_pos = doc.find("BODY").unwrap();
        let end_pos = doc.find("\\end{document}").unwrap();
        assert!(body_pos < end_pos);
        // 无 \end{document} 的模板也能兜底
        let p2 = parse_template("\\documentclass{article}");
        let doc2 = build_document(&p2, "X", "D", 1, None, "B2", "", ExamMode::QuestionsOnly);
        assert!(doc2.contains("B2"));
        assert!(doc2.contains("\\end{document}"));
        // 内置骨架：questionbox 环境 + __TITLE__ 替换
        let doc3 = build_document(
            &builtin_parsed(),
            "Y",
            "D",
            1,
            None,
            "QB",
            "",
            ExamMode::QuestionsOnly,
        );
        assert!(doc3.contains("QB"));
        assert!(doc3.contains("\\title{Y}"));
        assert!(doc3.contains("\\begin{document}"));
    }

    #[test]
    fn doc_level_wildcards_render() {
        let tpl = "\\title{__TITLE__（共 __COUNT__ 题 · __TOTAL_SCORE__ 分）}\n__DATE__\n__QUESTIONS__\n\\end{document}\n";
        let p = parse_template(tpl);
        let doc = build_document(
            &p,
            "期末",
            "2026 年 11 月 2 日",
            3,
            Some(30.0),
            "QS",
            "AS",
            ExamMode::WithAnswers,
        );
        assert!(doc.contains("期末（共 3 题 · 30 分）"));
        assert!(doc.contains("2026 年 11 月 2 日"));
        // 有 __QUESTIONS__ 但无 __ANSWERS__/==ANSWER== → 答案走旧包装并落在题末
        assert!(doc.contains("\\section*{参考答案}"));
        let q_pos = doc.find("QS").unwrap();
        let a_pos = doc.find("AS").unwrap();
        assert!(q_pos < a_pos);
        // 无总分 → __TOTAL_SCORE__ 空串
        let p2 = parse_template("__TOTAL_SCORE__");
        let doc2 = build_document(&p2, "T", "D", 0, None, "", "", ExamMode::QuestionsOnly);
        assert!(!doc2.contains("__TOTAL_SCORE__"));
    }

    #[test]
    fn question_and_answer_blocks_render() {
        // % ==QUESTION== 段逐题套用；__ANSWERS__ 声明了答案位置 → 不加旧包装
        let tpl = "% ==QUESTION==\n\\subsection*{第 __INDEX__ 题（__SCORE_LABEL__）}\n__STEM__\n% ==END==\n__QUESTIONS__\n% ==ANSWER==\n第 __INDEX__ 题答：__ANSWER__\n% ==END==\n__ANSWERS__\n\\end{document}\n";
        let p = parse_template(tpl);
        assert!(p.question_tpl.is_some());
        assert!(p.answer_tpl.is_some());
        // 段标记行不进骨架
        assert!(!p.skeleton.contains("==QUESTION=="));
        let vars = [
            ("__INDEX__", "1"),
            ("__STEM__", "题干A"),
            ("__ANSWER__", "答案A"),
            ("__SCORE_LABEL__", "5 分"),
            ("__SCORE__", "5"),
            ("__QTYPE__", ""),
            ("__DIFFICULTY__", ""),
            ("__CHAPTER__", ""),
            ("__KNOWLEDGE__", ""),
            ("__SOURCE__", ""),
            ("__TAGLINE__", ""),
        ];
        let q = substitute(p.question_tpl.as_deref().unwrap(), &vars);
        assert_eq!(q, "\\subsection*{第 1 题（5 分）}\n题干A\n");
        let a = substitute(p.answer_tpl.as_deref().unwrap(), &vars);
        assert_eq!(a, "第 1 题答：答案A\n");
        let doc = build_document(&p, "T", "D", 1, Some(5.0), &q, &a, ExamMode::WithAnswers);
        // 声明了答案位置 → 不出现旧版「参考答案」包装
        assert!(!doc.contains("\\section*{参考答案}"));
        assert!(doc.contains("第 1 题答：答案A"));
    }

    #[test]
    fn unknown_wildcards_are_preserved() {
        // 写错的通配符原样保留，方便在 PDF 里看到
        let tpl = "__TYPO__\n__STEM__\n__SCORE_LABEL__\n__SCORE__";
        let vars = [
            ("__INDEX__", "1"),
            ("__STEM__", "S"),
            ("__ANSWER__", ""),
            ("__SCORE_LABEL__", "5 分"),
            ("__SCORE__", "5"),
            ("__QTYPE__", ""),
            ("__DIFFICULTY__", ""),
            ("__CHAPTER__", ""),
            ("__KNOWLEDGE__", ""),
            ("__SOURCE__", ""),
            ("__TAGLINE__", ""),
        ];
        let out = substitute(tpl, &vars);
        assert!(out.contains("__TYPO__"));
        assert!(!out.contains("__STEM__"));
        // __SCORE__ 不得吃掉 __SCORE_LABEL__ 的前缀（长键先替换）
        assert!(out.contains("5 分"));
    }

    #[test]
    fn score_label_empty_when_no_score() {
        let vars = [
            ("__INDEX__", "2"),
            ("__STEM__", "S"),
            ("__ANSWER__", ""),
            ("__SCORE_LABEL__", ""),
            ("__SCORE__", ""),
            ("__QTYPE__", ""),
            ("__DIFFICULTY__", ""),
            ("__CHAPTER__", ""),
            ("__KNOWLEDGE__", ""),
            ("__SOURCE__", ""),
            ("__TAGLINE__", ""),
        ];
        let out = substitute("(__SCORE_LABEL__)", &vars);
        assert_eq!(out, "()");
    }
}
