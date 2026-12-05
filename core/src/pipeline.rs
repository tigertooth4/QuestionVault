//! AI 导入管线：PDF/图片 → 视觉模型转写 → LLM 分段 → LLM 结构化 → inbox 待确认队列。
//!
//! 设计原则：
//! - 全流程可断点重跑：inbox 里的批次就是一个个文件夹，失败重试无副作用；
//! - 人工确认后才入 questions/：AI 的转写/难度/知识点标签都可能错，确认队列是质量闸门；
//! - 原文有答案则保留原文（answer_ai_generated=false）；原文无答案则留空，由「批量生成答案」功能按需生成。

use crate::frontmatter;
use crate::llm::{json_value_complete, parse_json_lenient, LlmClient, Message};
use crate::model::{new_question_id, today, LlmConfig, QuestionDoc, QuestionMeta};
use crate::ocr::{
    PaddleCloudTranscriber, PaddleServerTranscriber, PageTranscriber, VisionLlmTranscriber,
};
use crate::vault::Vault;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Default)]
pub struct ImportProgress {
    pub job_id: String,
    pub phase: String, // "拆页" | "筛选" | "转写" | "分段" | "结构化" | "查重" | "完成"
    pub current: u32,
    pub total: u32,
    pub message: String,
    /// 本事件对应的页码（拆页/转写/结构化阶段给出；结构化时=正在处理题目所在页，
    /// 前端据此让页面截图条与高亮页跟随"正在处理哪道题"）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// 转写阶段：刚完成页的缩略图（data URL），前端展示"正在扫哪一页"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_image: Option<String>,
    /// 结构化阶段：正在处理的分段文本开头，前端展示"正在处理哪道题"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// 筛选阶段：被判定为非习题页而跳过的页码列表（1 起），前端在这些页的预览上盖 blackout 标注
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screened_out_pages: Option<Vec<u32>>,
    /// 转写阶段：刚完成页的 OCR Markdown 文本（截断），前端与页图并列展示便于核对
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
}

/// 中断信号的错误信息（与"失败"区分，前端收到后按"已中断"展示）
pub const CANCEL_MSG: &str = "导入已中断";

/// 中断检查：用户点了"中断"后，在页/题粒度上尽快停下。
pub fn check_cancel(cancel: &std::sync::atomic::AtomicBool) -> anyhow::Result<()> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        anyhow::bail!("{CANCEL_MSG}");
    }
    Ok(())
}

/// 暂停等待：暂停键置位时每 100ms 轮询，恢复后继续；暂停中也可被中断。
pub fn wait_if_paused(
    pause: &std::sync::atomic::AtomicBool,
    cancel: &std::sync::atomic::AtomicBool,
) -> anyhow::Result<()> {
    while pause.load(std::sync::atomic::Ordering::Relaxed) {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            anyhow::bail!("{CANCEL_MSG}");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub job_id: String,
    pub pages: u32,
    pub questions: u32,
    /// 因与已有题目语义重复而被自动丢弃的数量（明细见 errors）
    pub duplicates: u32,
    pub batch_dir: String,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum ImportInput {
    /// PDF + 可选的 1-based 页码白名单（None = 全部页）
    Pdf {
        path: PathBuf,
        pages: Option<Vec<usize>>,
    },
    Images(Vec<PathBuf>),
    /// LaTeX 源码：单个 .tex 文件，或含若干 .tex 的文件夹（按文件名顺序合并）
    Tex(PathBuf),
}

/// 解析页码范围字符串："128-141,215-228,300" → 有序的 1-based 页码列表。
/// 空串/空白返回 None（不过滤）；非法输入返回 Err。
pub fn parse_page_ranges(s: &str) -> Result<Option<Vec<usize>>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let mut set: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for part in s.split([',', '，']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-').or_else(|| part.split_once('–')) {
            let a: usize = a
                .trim()
                .parse()
                .context("页码范围格式错误（起页不是数字）")?;
            let b: usize = b
                .trim()
                .parse()
                .context("页码范围格式错误（止页不是数字）")?;
            anyhow::ensure!(a >= 1 && b >= a && b <= 100_000, "页码范围不合理：{part}");
            for p in a..=b {
                set.insert(p);
            }
        } else {
            let p: usize = part.parse().context("页码范围格式错误（不是数字）")?;
            anyhow::ensure!(p >= 1 && p <= 100_000, "页码超出范围：{p}");
            set.insert(p);
        }
    }
    anyhow::ensure!(!set.is_empty(), "页码范围为空");
    Ok(Some(set.into_iter().collect()))
}

const SEGMENT_PROMPT: &str = r#"下面是若干页试题的 Markdown 转写（以 "===== 第 n 页 =====" 分隔）。
请将其切分为独立的题目，输出 JSON 数组，每个元素：
{"no": <序号从1开始>, "page": <该题首次出现的页码>, "text": "<该题完整转写，含题号>", "has_figure": <bool, 题目是否含图形[FIGURE]>}
要求：不遗漏任何题目；子题（如 (1)(2)）属于同一题；page 按转写中的页标头填写；只输出 JSON。
关键：text 必须是该题转写原文的完整逐字拷贝（页标头除外），不得概括、缩写、改写或省略任何小问。"#;

/// v0.23.0 「不导入例题」时追加到分段提示词的约束：
/// 让 LLM 在切分阶段就把讲解性例题（例 3.1 / 例2、 这类题号）排除在输出外。
const SKIP_EXAMPLES_NOTE: &str = r#"
另外：只切分需要练习/测验的「习题」（题号常为 1. 2. 3. / (1)(2) / 习题16.5 等）。以「例 3.1」「例2、」「例3：」等例题题号开头的**讲解性例题**（书中带解答演示的例子）不要纳入输出；习题正文里引用例题字样不受影响。只输出 JSON。"#;

/// v0.23.0 例题的兜底识别：分段结果里题号形如「例 3.1」「例2、」「例3：」开头的文本。
/// LLM 漏判时按此规则过滤（识别方案见 README）。
fn looks_like_example(text: &str) -> bool {
    let t = text.trim_start();
    let Some(rest) = t.strip_prefix('例') else {
        return false;
    };
    let rest = rest.trim_start();
    // 例 后必须是数字编号（例3.1 / 例 2、 / 例 16.5）：先吃掉全部数字与小数点，
    // 再看终止字符——空白/题号分隔符/结尾才算例题；「例如」「例3个」等正文用语排除。
    let mut chars = rest.chars().peekable();
    if !matches!(chars.peek(), Some(c) if c.is_ascii_digit()) {
        return false;
    }
    while matches!(chars.peek(), Some(c) if c.is_ascii_digit() || *c == '.') {
        chars.next();
    }
    match chars.next() {
        None => true,
        Some(c) => c.is_whitespace() || "、．.:：)）".contains(c),
    }
}

/// OCR 通道选择：云服务、本地服务，或视觉大模型。
pub enum OcrMode {
    PaddleCloud { api_url: String, token: String },
    Paddle { url: String },
    VisionLlm,
}

const STRUCTURE_PROMPT: &str = r#"请把下面的试题转写整理为题仓结构化数据，输出 JSON：
{
  "body_markdown": "<题目正文 Markdown，公式用 LaTeX，[FIGURE] 占位保留>",
  "answer_markdown": "<参考答案 Markdown；仅当转写内容中已含答案时保留，否则留空字符串，不要自行编写答案>",
  "answer_from_source": <bool，答案是否来自原文>,
  "qtype": "<选择|填空|判断|计算|证明|简答|综合 之一>",
  "chapter": "<所属章节，格式：一级章节/二级主题（如 多元函数微分学/偏导数）；无明确二级主题时只写一级章节>",
  "knowledge": [<至多5个知识点>],
  "keywords": [<至多5个关键词>],
  "difficulty": <1-5 的整数>,
  "score": <分值，无法判断则 null>,
  "figure_bbox": [<若 body_markdown 含 [FIGURE]，给出该图在页面图像中的区域 [x1, y1, x2, y2]（相对坐标 0-1，左上为原点，x 向右 y 向下）；无图、找不到或不确定则为 null>]
}
注意：body_markdown 中不要包含答案；答案单独放入 answer_markdown。同一文档里相同层级的中文名必须一致。
公式格式：行内用 $...$；普通行间公式用 $$...$$；align/align*/alignat/gather/multline 等独立显示环境必须用 \[...\] 包裹，禁止用 $$...$$ 包裹；删除 \displaylimits。
关键：body_markdown 必须逐字完整包含转写的全部题目内容（含所有小问 (1)(2)…），不得概括、缩写、省略，也不得自行编写「待补充」「原题略」之类的占位文字；转写里有什么就保留什么。"#;

/// 章节白名单提示段：导入整本书时先登记目录，AI 只能把题目归入这些既有章节。
fn chapter_prompt_section(chapters: Option<&[String]>) -> String {
    match chapters {
        Some(list) if !list.is_empty() => format!(
            "本题库的章节目录如下。chapter 字段必须原样输出下列路径之一，不得改写、不得新增；             确实无法归入任何目录时输出空字符串：
{}",
            list.iter().map(|c| format!("- {c}")).collect::<Vec<_>>().join("
")
        ),
        _ => String::new(),
    }
}

/// 把模型输出的章节约束到既有目录内：精确匹配 → 末级名匹配 → 包含匹配，都不中则 None（归未分类）。
pub fn constrain_chapter(ch: Option<String>, allowed: Option<&[String]>) -> Option<String> {
    let raw = ch?;
    let ch = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '/' | '\\' | '、' | '.' | '。'))
        .trim()
        .to_string();
    if ch.is_empty() {
        return None;
    }
    let Some(list) = allowed else { return Some(ch) };
    if list.is_empty() {
        return Some(ch);
    }
    if let Some(hit) = list.iter().find(|a| a.trim() == ch) {
        return Some(hit.clone());
    }
    // 模型常只写末级主题名（"偏导数" → "多元函数微分学/偏导数"）
    if let Some(hit) = list
        .iter()
        .find(|a| a.rsplit('/').next().map(str::trim) == Some(ch.as_str()))
    {
        return Some(hit.clone());
    }
    // 一方包含另一方（模型加了书名号/空格等杂质）
    if let Some(hit) = list
        .iter()
        .find(|a| ch.contains(a.trim()) || a.trim().contains(&ch))
    {
        return Some(hit.clone());
    }
    None
}

/// 执行一次导入任务（在后台线程中运行）。
pub fn run_import(
    job_id: &str,
    vault: &Vault,
    cfg: &LlmConfig,
    input: &ImportInput,
    ocr: &OcrMode,
    screen_exercises: bool,
    // v0.23.0 不导入例题：分段阶段排除讲解性例题（LLM 识别 + 题号规则兜底）
    skip_examples: bool,
    cancel: &std::sync::atomic::AtomicBool,
    pause: &std::sync::atomic::AtomicBool,
    chapters: Option<Vec<String>>,
    // 导入页必填的题目来源：教科书/习题集/网络资源/试卷/竞赛/考研真题/自拟题目/其它（+题库自定义大类），整批统一
    source: Option<String>,
    // 来源详细说明（除「其它」外必填）：如教科书→书名、试卷→年代/期中/期末
    source_detail: Option<String>,
    // 按目录结构导入时的强制章节：跳过 LLM 章节判定，整批题目统一归入该章节
    force_chapter: Option<String>,
    on_progress: impl Fn(ImportProgress) + Send + Sync,
) -> Result<ImportReport> {
    let client = LlmClient::new(cfg.clone())?;
    let ch_prompt = chapter_prompt_section(chapters.as_deref());
    let boxed: Box<dyn PageTranscriber + '_> = match ocr {
        OcrMode::Paddle { url } => Box::new(PaddleServerTranscriber::new(url)?),
        OcrMode::PaddleCloud { api_url, token } => {
            Box::new(PaddleCloudTranscriber::new(api_url, token)?)
        }
        OcrMode::VisionLlm => Box::new(VisionLlmTranscriber { client: &client }),
    };
    let transcriber: &dyn PageTranscriber = boxed.as_ref();

    // ---- 1. 拆页 ----
    on_progress(ImportProgress {
        job_id: job_id.into(),
        phase: "拆页".into(),
        current: 0,
        total: 0,
        message: "准备输入文件…".into(),
        ..Default::default()
    });
    // (原始 PDF 页码, 页图)——页码范围导入时页码即真实页码，OCR/分段事件与页标头一致。
    let mut tagged = collect_pages(input, job_id, cancel, &on_progress)?;
    let mut total = tagged.len() as u32;
    let mut page_nos: Vec<u32> = tagged.iter().map(|(n, _)| *n).collect();
    let mut pages: Vec<PathBuf> = tagged.drain(..).map(|(_, p)| p).collect();
    if total == 0 {
        anyhow::bail!("未找到可处理的页面（PDF 拆页失败、页码范围无匹配页，或图片列表为空）");
    }
    // 拆页进度（含逐页缩略图）已在 collect_pages 内随渲染实时发出。
    let mut errors: Vec<String> = Vec::new();

    // ---- 1.5 智能筛选习题页（便宜判别，非习题页跳过昂贵的精转写） ----
    if screen_exercises {
        match screen_exercise_pages(
            &client,
            &cfg.vision_model,
            &pages,
            job_id,
            cancel,
            pause,
            &on_progress,
        ) {
            Ok(flags) => {
                let kept = flags.iter().filter(|b| **b).count();
                let skipped_pages: Vec<u32> = flags
                    .iter()
                    .enumerate()
                    .filter(|(_, keep)| !**keep)
                    .map(|(i, _)| i as u32 + 1)
                    .collect();
                on_progress(ImportProgress {
                    job_id: job_id.into(),
                    phase: "筛选".into(),
                    current: kept as u32,
                    total,
                    message: format!("筛选：{kept}/{} 页疑似习题页", flags.len()),
                    screened_out_pages: Some(skipped_pages.clone()),
                    ..Default::default()
                });
                if kept < flags.len() {
                    errors.push(format!(
                        "智能筛选：跳过 {} 页非习题页（第 {} 页）",
                        skipped_pages.len(),
                        list_nums(&skipped_pages)
                    ));
                }
                let mut kept_pages = Vec::with_capacity(kept);
                let mut kept_nos = Vec::with_capacity(kept);
                for ((p, no), keep) in pages.into_iter().zip(page_nos).zip(flags) {
                    if keep {
                        kept_pages.push(p);
                        kept_nos.push(no);
                    }
                }
                pages = kept_pages;
                page_nos = kept_nos;
                total = pages.len() as u32;
                if total == 0 {
                    anyhow::bail!(
                        "筛选后没有含习题的页面：请检查页码范围，或取消「智能筛选习题页」重试"
                    );
                }
            }
            Err(e) => {
                errors.push(format!("习题页筛选失败（{e}），已按全部页面继续转写"));
            }
        }
    }

    // ---- 2. 逐页转写（并发 OCR_CONCURRENCY 路；本地 sidecar 串行处理请求，同样安全） ----
    let mut page_texts: Vec<String> = vec![String::new(); pages.len()];
    {
        use std::sync::mpsc;
        let (tx, rx) = mpsc::channel::<(usize, Result<String>)>();
        let mut completed = 0u32;
        let pages_ref = &pages;
        let page_nos_ref = &page_nos;
        let transcriber_ref = transcriber;
        std::thread::scope(|s| {
            let mut next = 0usize;
            let mut in_flight = 0usize;
            while next < pages.len() || in_flight > 0 {
                // 暂停点：派发下一页之前等待（正在转写的页会自然完成）
                if wait_if_paused(pause, cancel).is_err() {
                    // 暂停中被中断：等已派发的转写线程结束后统一报错退出（scope 外 check_cancel 抛出）
                    while rx.recv().is_ok() {}
                    return;
                }
                while next < pages.len() && in_flight < OCR_CONCURRENCY {
                    let idx = next;
                    next += 1;
                    in_flight += 1;
                    let tx = tx.clone();
                    s.spawn(move || {
                        let r = transcriber_ref.transcribe(&pages_ref[idx]);
                        let _ = tx.send((idx, r));
                    });
                }
                match rx.recv() {
                    Ok((idx, r)) => {
                        in_flight -= 1;
                        completed += 1;
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            // 中断：等已派发的转写线程自然结束（结果丢弃），scope 外统一报错退出
                            while rx.recv().is_ok() {}
                            return;
                        }
                        on_progress(ImportProgress {
                            job_id: job_id.into(),
                            phase: "转写".into(),
                            current: completed,
                            total,
                            message: format!("转写第 {}/{} 页…", completed, total),
                            page: Some(page_nos_ref[idx]),
                            page_image: r
                                .as_ref()
                                .ok()
                                .and_then(|_| downscale_data_url(&pages_ref[idx], 720).ok()),
                            // v0.26.0 转写结果与页图并列预览：截断 2000 字足够核对，避免事件过大
                            ocr_text: r
                                .as_ref()
                                .ok()
                                .map(|t| t.chars().take(2000).collect::<String>()),
                            ..Default::default()
                        });
                        match r {
                            Ok(t) => page_texts[idx] = t,
                            Err(e) => errors.push(format!("第 {} 页转写失败：{e}", idx + 1)),
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        check_cancel(cancel)?;
        wait_if_paused(pause, cancel)?;
    }

    // ---- 3. 分段（分块调用） ----
    // v0.27.0：不再一次调用处理全部页。分段提示词要求逐字拷贝每道题，
    // 输出体量约等于输入体量；80 页习题一次调用必超模型输出上限被截断，
    // 而容错解析（配平括号扫描）会把截断的半截 JSON 当合法数组静默吞掉——
    // 不报错、不触发兜底，80 页只切出 42 题就是这种静默截断。改为按页数/字符数
    // 分块逐块切分；块失败或输出被截断时按页对半细分重试，仍失败按题号规则兜底，
    // 保证转写成果不因一次输出失常而全部作废。
    let chunks = build_segment_chunks(&page_texts, &page_nos);
    let nchunks = chunks.len() as u32;
    let mut segments: Vec<Segment> = Vec::new();
    let mut seg_fallback = false;
    for (ci, chunk) in chunks.iter().enumerate() {
        check_cancel(cancel)?;
        wait_if_paused(pause, cancel)?;
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "分段".into(),
            current: ci as u32 + 1,
            total: nchunks,
            message: format!("切分题目（第 {}/{} 块）…", ci + 1, nchunks),
            ..Default::default()
        });
        match segment_text(&client, &cfg.model, skip_examples, chunk, 0) {
            Ok(mut segs) => segments.append(&mut segs),
            Err(reason) => {
                errors.push(format!("{reason}，该块已按题号规则兜底"));
                seg_fallback = true;
                segments.append(&mut heuristic_segments(chunk));
            }
        }
    }
    // 各块内部题号独立，拼接后统一重排
    for (i, s) in segments.iter_mut().enumerate() {
        s.no = i as u32 + 1;
    }
    if seg_fallback && !segments.is_empty() {
        errors.push(format!(
            "题号规则兜底切分出 {} 题：若远少于书上题数，多为题号格式未识别、整页被合并",
            segments.len()
        ));
    }
    // v0.23.0 例题过滤：LLM 已按提示词排除，这里再按题号规则兜底一遍
    if skip_examples {
        let before = segments.len();
        let mut dropped_nos: Vec<u32> = Vec::new();
        segments.retain(|s| {
            let keep = !looks_like_example(&s.text);
            if !keep {
                dropped_nos.push(s.no);
            }
            keep
        });
        let dropped = before - segments.len();
        if dropped > 0 {
            errors.push(format!(
                "按「不导入例题」过滤 {dropped} 道例题（题号 {}）",
                list_nums(&dropped_nos)
            ));
        }
    }
    if segments.is_empty() {
        bail!("分段失败：LLM 输出无法解析，规则兜底也未找到任何题目");
    }
    on_progress(ImportProgress {
        job_id: job_id.into(),
        phase: "分段".into(),
        current: 1,
        total: 1,
        message: format!("切分出 {} 题…", segments.len()),
        ..Default::default()
    });
    let seg_total = segments.len() as u32;

    // ---- 4. 逐题结构化 → 语义查重 → 写入 inbox ----
    let batch_dir = vault.inbox_dir().join(format!(
        "batch-{}-{}",
        today().replace('-', ""),
        &job_id[..job_id.len().min(8)]
    ));
    fs::create_dir_all(&batch_dir)?;

    let mut drafts: Vec<PendingDraft> = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        if seg.text.trim().is_empty() {
            continue;
        }
        wait_if_paused(pause, cancel)?;
        // 含图的题附上原页图片，便于核对与留档
        let page_idx = seg_page_index(seg, i, &page_texts, pages.len());
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "结构化".into(),
            current: i as u32 + 1,
            total: seg_total,
            message: format!("结构化第 {} 题…", i + 1),
            // v0.24.1：让扫描预览/截图条跟随"正在结构化的题"所在页
            page: page_idx.map(|x| page_nos[x]),
            page_image: page_idx.and_then(|x| downscale_data_url(&pages[x], 720).ok()),
            snippet: Some(seg.text.chars().take(120).collect()),
            ..Default::default()
        });
        let mut msgs = vec![Message::text(
            "user",
            &format!(
                "{STRUCTURE_PROMPT}\n\n{ch_prompt}\n\n转写内容：\n{}",
                seg.text
            ),
        )];
        let mut image_name: Option<String> = None;
        if seg.has_figure {
            if let Some(idx) = page_idx {
                if let Ok(url) = crate::llm::image_data_url(&pages[idx]) {
                    msgs = vec![Message::vision(
                        &format!(
                            "{STRUCTURE_PROMPT}\n\n{ch_prompt}\n\n转写内容：\n{}",
                            seg.text
                        ),
                        &[url],
                    )];
                    image_name = Some("img1.png".into());
                }
            }
        }
        let draft: StructuredQuestion =
            match structure_segment(&client, &cfg.model, &msgs, &seg.text) {
                Ok(d) => d,
                Err(e) => {
                    // 兜底：原始转写直用（页标头/题号剥掉），题干不丢；章节/知识点等
                    // 元数据缺失由待确认队列人工补。answer_from_source=true 使占位答案
                    // 不被误标为「AI 生成」。
                    errors.push(format!(
                        "第 {} 题{}结构化不完整（{e}），已保留原始转写全文",
                        seg.no,
                        seg.page
                            .map(|p| format!("（第 {p} 页）"))
                            .unwrap_or_default()
                    ));
                    StructuredQuestion {
                        body_markdown: strip_leading_number(strip_page_headers(&seg.text).trim())
                            .to_string(),
                        answer_markdown: String::new(),
                        answer_from_source: true,
                        qtype: None,
                        chapter: None,
                        knowledge: Vec::new(),
                        keywords: Vec::new(),
                        difficulty: None,
                        score: None,
                        figure_bbox: None,
                    }
                }
            };

        let id = new_question_id();
        // 去掉题目前导的原始序号（题号由题库/组卷统一生成）
        let mut body = crate::ocr::normalize_ocr_math(&strip_leading_score(strip_leading_number(
            draft.body_markdown.trim(),
        )));
        // 只对原文已含答案的题目转写答案；原文无答案的题目留空，不自动生成。
        let answer = crate::ocr::normalize_ocr_math(draft.answer_markdown.trim());
        let answer_ai_flag = !draft.answer_from_source && !answer.is_empty();
        if !body.contains("[FIGURE]") && seg.has_figure {
            body.push_str("\n\n[FIGURE]");
        }
        if image_name.is_some() {
            body = body.replace("[FIGURE]", "![题目配图](./img1.png)");
        }
        let has_tikz = body.contains("```tikz");
        let draft_page = seg.page.or_else(|| page_idx.map(|x| page_nos[x]));
        drafts.push(PendingDraft {
            id,
            body,
            answer,
            page: draft_page,
            qtype: draft.qtype.filter(|s| !s.is_empty()),
            chapter: force_chapter
                .clone()
                .or_else(|| constrain_chapter(draft.chapter, chapters.as_deref())),
            source: source.clone(),
            source_detail: source_detail.clone(),
            knowledge: draft.knowledge.into_iter().take(5).collect(),
            keywords: draft.keywords.into_iter().take(5).collect(),
            difficulty: draft.difficulty.map(|d| d.clamp(1, 5)),
            score: draft.score,
            has_images: image_name.is_some(),
            has_tikz,
            answer_ai_generated: answer_ai_flag,
            image: image_name
                .zip(page_idx)
                .map(|(n, i)| (n, i, draft.figure_bbox)),
            duplicate_of: None,
            duplicate_similarity: None,
        });
    }

    check_cancel(cancel)?;
    wait_if_paused(pause, cancel)?;
    let (drafts, duplicates) = semantic_dedup(
        vault,
        cfg,
        &client,
        job_id,
        drafts,
        &on_progress,
        &mut errors,
    );
    let mut count = 0u32;
    for d in &drafts {
        write_draft(&batch_dir, d, &pages)?;
        count += 1;
    }

    on_progress(ImportProgress {
        job_id: job_id.into(),
        phase: "完成".into(),
        current: seg_total,
        total: seg_total,
        message: format!("完成：{count} 题进入待确认队列（自动去重 {duplicates} 题）"),
        ..Default::default()
    });
    Ok(ImportReport {
        job_id: job_id.into(),
        pages: total,
        questions: count,
        duplicates,
        batch_dir: batch_dir.to_string_lossy().to_string(),
        errors,
    })
}

/// 图片页定位：优先用分段结果里的 page 字段；缺失时退回"非空页轮转"近似。
fn seg_page_index(
    seg: &Segment,
    seg_idx: usize,
    page_texts: &[String],
    npages: usize,
) -> Option<usize> {
    if let Some(p) = seg.page {
        if p >= 1 && (p as usize) <= npages {
            return Some(p as usize - 1);
        }
    }
    let nonempty: Vec<usize> = page_texts
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.is_empty())
        .map(|(i, _)| i)
        .collect();
    if nonempty.is_empty() {
        None
    } else {
        Some(nonempty[seg_idx % nonempty.len()])
    }
}

/// PDF → 逐页 JPEG（pdftoppm）。多进程并行渲染 + 边渲染边发真实进度事件；
/// 图片输入直接返回。
fn collect_pages(
    input: &ImportInput,
    job_id: &str,
    cancel: &std::sync::atomic::AtomicBool,
    on_progress: &(impl Fn(ImportProgress) + Sync),
) -> Result<Vec<(u32, PathBuf)>> {
    match input {
        ImportInput::Tex(_) => anyhow::bail!("LaTeX 源码请走 run_latex_import"),
        ImportInput::Images(v) => Ok((1..=v.len() as u32).zip(v.iter().cloned()).collect()),
        ImportInput::Pdf {
            path: pdf,
            pages: only,
        } => {
            let out_dir = std::env::temp_dir().join(format!("qv-pages-{job_id}"));
            fs::create_dir_all(&out_dir)?;
            // macOS 打包 App 不继承 shell PATH，必须显式定位（Homebrew 在 /opt/homebrew/bin）
            let pdftoppm = crate::bins::find_bin("pdftoppm").ok_or_else(|| {
                anyhow::anyhow!(
                    "找不到 pdftoppm（poppler 未安装）。Mac 请先运行：brew install poppler"
                )
            })?;

            // 选中页（1-based）→ 连续区段；未指定页码范围则整本。
            let selected: Vec<u32> = only
                .clone()
                .map(|v| v.into_iter().map(|n| n as u32).collect())
                .unwrap_or_else(|| {
                    // pdfinfo 取总页数；取不到就保守渲染前 500 页（超出会被 pdftoppm 截断）
                    pdf_page_count(pdf)
                        .map(|n| (1..=n).collect::<Vec<u32>>())
                        .unwrap_or_else(|| (1..=500u32).collect::<Vec<u32>>())
                });
            if selected.is_empty() {
                return Ok(Vec::new());
            }
            let total = selected.len() as u32;
            let runs = contiguous_runs(&selected);

            // 把各区段切成 ≤8 页的小块，限流并行渲染（poppler 单进程只吃单核）
            const CHUNK: u32 = 8;
            let mut chunks: Vec<(u32, u32)> = Vec::new();
            for (s, e) in runs {
                let mut s = s;
                while s <= e {
                    let end = (s + CHUNK - 1).min(e);
                    chunks.push((s, end));
                    s = end + 1;
                }
            }
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(2, 6)
                .min(chunks.len());

            // -jpeg -jpegopt quality=90：编码远快于 PNG、文件小 2-4 倍（云端 OCR 上传也更快），
            // 识别质量无损。页码范围提前传给 -f/-l，不渲染被筛掉的页。
            let mut children: Vec<(u32, u32, std::process::Child)> = Vec::new();
            let mut spawned = 0usize;
            let mut failed = false;
            let mut emitted: std::collections::HashSet<u32> = std::collections::HashSet::new();
            let mut done_pages = 0u32;

            let reap = |children: &mut Vec<(u32, u32, std::process::Child)>| {
                children.retain_mut(|(_, _, c)| match c.try_wait() {
                    Ok(Some(_)) => false,
                    _ => true,
                });
            };
            let emit_new =
                |emitted: &mut std::collections::HashSet<u32>,
                 done_pages: &mut u32,
                 children: &mut Vec<(u32, u32, std::process::Child)>| {
                    reap(children);
                    let mut new_pages: Vec<(u32, PathBuf)> = fs::read_dir(&out_dir)
                        .ok()
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jpg"))
                        .filter_map(|p| {
                            p.file_stem()
                                .and_then(|s| s.to_str())
                                .and_then(|s| s.strip_prefix("page-"))
                                .and_then(|n| n.parse::<u32>().ok())
                                .map(|n| (n, p))
                        })
                        .filter(|(n, _)| selected.contains(n) && emitted.insert(*n))
                        .collect();
                    new_pages.sort();
                    for (n, p) in new_pages {
                        *done_pages += 1;
                        // v0.26.10 全部页都发缩略图（v0.26.4 只发前 80 页，第 81 页起前端显示空白）；
                        // 页数很多时降低宽度把事件总量控制住。page 必须带原始页码 n
                        // （与转写阶段一致），否则截图条会混入两套键、角标页码混乱。
                        let width = if total > 150 { 240 } else { 360 };
                        let img = downscale_data_url(&p, width).unwrap_or_default();
                        on_progress(ImportProgress {
                            job_id: job_id.into(),
                            phase: "拆页".into(),
                            current: *done_pages,
                            total,
                            message: format!("拆出第 {}/{total} 页", *done_pages),
                            page: Some(n),
                            page_image: Some(img),
                            ..Default::default()
                        });
                    }
                };

            while spawned < chunks.len() || !children.is_empty() {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    for (_, _, c) in &mut children {
                        let _ = c.kill();
                    }
                    anyhow::bail!("已取消");
                }
                reap(&mut children);
                while spawned < chunks.len() && children.len() < workers {
                    let (s, e) = chunks[spawned];
                    let mut cmd = std::process::Command::new(&pdftoppm);
                    cmd.args(["-jpeg", "-jpegopt", "quality=90", "-r", "200"])
                        .args(["-f", &s.to_string(), "-l", &e.to_string()])
                        .arg(pdf)
                        .arg(out_dir.join("page"));
                    match cmd.spawn() {
                        Ok(child) => children.push((s, e, child)),
                        Err(_) => failed = true,
                    }
                    spawned += 1;
                }
                emit_new(&mut emitted, &mut done_pages, &mut children);
                if failed && children.is_empty() && spawned == chunks.len() {
                    anyhow::bail!("pdftoppm 拆页失败");
                }
                if !children.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
            emit_new(&mut emitted, &mut done_pages, &mut children);

            let mut tagged: Vec<(u32, PathBuf)> = fs::read_dir(&out_dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jpg"))
                .filter_map(|p| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.strip_prefix("page-"))
                        .and_then(|n| n.parse::<u32>().ok())
                        .map(|n| (n, p))
                })
                .filter(|(n, _)| selected.contains(n))
                .collect();
            tagged.sort();
            if tagged.len() < total as usize {
                anyhow::bail!(
                    "pdftoppm 拆页不完整：期望 {total} 页，实得 {} 页",
                    tagged.len()
                );
            }
            Ok(tagged)
        }
    }
}

/// 用 pdfinfo 读 PDF 总页数（poppler 自带；缺失时返回 None）。
fn pdf_page_count(pdf: &Path) -> Option<u32> {
    let bin = crate::bins::find_bin("pdfinfo")?;
    let out = std::process::Command::new(bin).arg(pdf).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("Pages:"))
        .and_then(|l| l.trim().parse::<u32>().ok())
}

/// 把有序页码列表合并成连续区段 [(start, end)]。
fn contiguous_runs(nums: &[u32]) -> Vec<(u32, u32)> {
    let mut nums = nums.to_vec();
    nums.sort_unstable();
    nums.dedup();
    let mut runs = Vec::new();
    let mut it = nums.iter().copied().peekable();
    while let Some(s) = it.next() {
        let mut e = s;
        while let Some(&n) = it.peek() {
            if n == e + 1 {
                e = n;
                it.next();
            } else {
                break;
            }
        }
        runs.push((s, e));
    }
    runs
}

/// 转写并发路数（云服务任务制天然异步，本地 sidecar 串行处理请求不受影响）。
const OCR_CONCURRENCY: usize = 4;
/// 习题页筛选：每批送视觉模型的缩略图数量、缩略图最大宽度。
const SCREEN_BATCH: usize = 6;
const SCREEN_WIDTH: u32 = 1000;

/// 把书页压成窄 JPEG 的 data URL（送视觉模型做习题页筛选，省 token）。
fn downscale_data_url(path: &Path, max_width: u32) -> Result<String> {
    use base64::Engine;
    let img = image::ImageReader::open(path)?
        .with_guessed_format()?
        .decode()?;
    let img = if img.width() > max_width {
        let h = ((img.height() as f64) * (max_width as f64) / (img.width() as f64))
            .round()
            .max(1.0) as u32;
        image::DynamicImage::ImageRgb8(image::imageops::resize(
            &img.to_rgb8(),
            max_width,
            h,
            image::imageops::FilterType::Triangle,
        ))
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(rgb).write_to(&mut buf, image::ImageFormat::Jpeg)?;
    Ok(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    ))
}

/// 智能筛选习题页：把书页缩略图分批送视觉模型判别"是否含练习题正文"。
/// 只负责返回每页的保留标记；任何失败都由调用方保守处理（保留全部页）。
fn screen_exercise_pages(
    client: &LlmClient,
    vision_model: &str,
    pages: &[PathBuf],
    job_id: &str,
    cancel: &std::sync::atomic::AtomicBool,
    pause: &std::sync::atomic::AtomicBool,
    on_progress: &(impl Fn(ImportProgress) + Sync),
) -> Result<Vec<bool>> {
    let nbatches = pages.len().div_ceil(SCREEN_BATCH);
    let mut flags = vec![true; pages.len()];
    for (bi, batch) in pages.chunks(SCREEN_BATCH).enumerate() {
        check_cancel(cancel)?;
        wait_if_paused(pause, cancel)?;
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "筛选".into(),
            current: bi as u32 + 1,
            total: nbatches as u32,
            message: format!("筛选习题页（第 {}/{} 批）…", bi + 1, nbatches),
            ..Default::default()
        });
        let mut urls = Vec::with_capacity(batch.len());
        for p in batch {
            urls.push(downscale_data_url(p, SCREEN_WIDTH)?);
        }
        let start = bi * SCREEN_BATCH + 1;
        let prompt = format!(
            "将依次收到 {} 张书页缩略图，按顺序对应第 {} 至 {} 页。\
             请判断每页是否包含练习题正文（特征：成编号的题目列表，如 1. 2. 3. 或（1）（2），\
             或印有 习题/练习/复习题 字样）。目录、正文讲解、例题前的概念叙述、答案页都不算。\
             只输出 JSON：{{\"results\": [<按图片顺序的 true/false 数组>]}}，无法确定的页输出 true。",
            batch.len(),
            start,
            start + batch.len() - 1
        );
        let msg = Message::vision(&prompt, &urls);
        if let Ok(v) = client.chat_json(vision_model, &[msg]) {
            if let Some(arr) = v["results"].as_array() {
                if arr.len() == batch.len() {
                    for (f, b) in flags[bi * SCREEN_BATCH..].iter_mut().zip(arr) {
                        *f = b.as_bool().unwrap_or(true);
                    }
                    continue;
                }
            }
        }
        // 解析失败/长度不符：这批保守保留
    }
    Ok(flags)
}

#[derive(Debug, serde::Deserialize)]
struct Segment {
    #[serde(default)]
    no: u32,
    #[serde(alias = "content", alias = "markdown", alias = "body")]
    text: String,
    #[serde(default)]
    has_figure: bool,
    /// 题目首次出现的页码（1 起）；模型不给则为 None，退回近似定位
    #[serde(default)]
    page: Option<u32>,
}

/// 宽松地把模型的分段输出解析成题目数组。模型实际输出形态多变：
/// 顶层数组、`{"questions": [...]}` 等包壳、单题对象、以序号/页码为键的 map，都尽量吃掉。
/// v0.27.0 分段分块上限：单块最多页数 / 字符数（含页标头）。
/// 一次调用处理全部书页时输出≈输入必超模型输出上限被截断（见分段调用处注释）。
const SEG_CHUNK_PAGES: usize = 8;
const SEG_CHUNK_CHARS: usize = 12_000;
/// 单块输出被截断/无法解析时按页对半细分重试的最大深度（2 ⇒ 块最小可分到约 2 页）。
const SEG_SPLIT_MAX_DEPTH: u32 = 2;

/// 把全部书页转写按页数/字符数上限分块，返回各块文本（均含页标头，块间不重叠）。
fn build_segment_chunks(page_texts: &[String], page_nos: &[u32]) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut cur_pages = 0usize;
    for (i, t) in page_texts.iter().enumerate() {
        let header = format!("===== 第 {} 页 =====\n{t}", page_nos[i]);
        let over = cur_pages >= SEG_CHUNK_PAGES
            || (!cur.is_empty() && cur.len() + header.len() + 2 > SEG_CHUNK_CHARS);
        if over {
            chunks.push(std::mem::take(&mut cur));
            cur_pages = 0;
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(&header);
        cur_pages += 1;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

/// 在页标头边界处把书页转写对半分（供截断/解析失败细分重试用）；
/// 页数不足 2 页或某一侧为空时返回 None。
fn split_pages_at_half(joined: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = joined.lines().collect();
    let header_idx: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| parse_page_header(l.trim()).map(|_| i))
        .collect();
    if header_idx.len() < 2 {
        return None;
    }
    let mid = header_idx[header_idx.len() / 2];
    let a = lines[..mid].join("\n");
    let b = lines[mid..].join("\n");
    if a.trim().is_empty() || b.trim().is_empty() {
        return None;
    }
    Some((a, b))
}

/// 对一块书页转写做 LLM 分段。输出疑似被截断（配平括号扫描救活的半截 JSON）
/// 或形态无法消化时，按页对半细分重试（最多 SEG_SPLIT_MAX_DEPTH 层）；
/// 彻底失败返回 Err（附原因），由调用方按题号规则兜底。
fn segment_text(
    client: &LlmClient,
    model: &str,
    skip_examples: bool,
    text: &str,
    depth: u32,
) -> Result<Vec<Segment>, String> {
    let base = if skip_examples {
        format!("{SEGMENT_PROMPT}{SKIP_EXAMPLES_NOTE}")
    } else {
        SEGMENT_PROMPT.to_string()
    };
    let prompt = format!("{base}\n\n{text}");
    let raw = client
        .chat(model, &[Message::text("user", &prompt)], true)
        .map_err(|e| format!("LLM 分段请求失败（{e}）"))?;
    if !json_value_complete(&raw) {
        // 输出被 max_tokens 截断：对半细分重试，让每块的逐字拷贝都放得进输出窗口
        if depth < SEG_SPLIT_MAX_DEPTH {
            if let Some((a, b)) = split_pages_at_half(text) {
                let mut sa = segment_text(client, model, skip_examples, &a, depth + 1)?;
                let mut sb = segment_text(client, model, skip_examples, &b, depth + 1)?;
                sa.append(&mut sb);
                return Ok(sa);
            }
        }
        return Err("LLM 分段输出被截断".to_string());
    }
    let v = parse_json_lenient(&raw).map_err(|e| format!("LLM 分段输出无法解析（{e}）"))?;
    match coerce_segments(&v) {
        Some(segs) => Ok(segs),
        None => {
            if depth < SEG_SPLIT_MAX_DEPTH {
                if let Some((a, b)) = split_pages_at_half(text) {
                    let mut sa = segment_text(client, model, skip_examples, &a, depth + 1)?;
                    let mut sb = segment_text(client, model, skip_examples, &b, depth + 1)?;
                    sa.append(&mut sb);
                    return Ok(sa);
                }
            }
            Err(format!(
                "LLM 分段输出形态无法消化（模型返回：{}）",
                preview_json(&v)
            ))
        }
    }
}

fn coerce_segments(v: &serde_json::Value) -> Option<Vec<Segment>> {
    if let Ok(segs) = serde_json::from_value::<Vec<Segment>>(v.clone()) {
        return Some(segs);
    }
    // 常见包壳键名（递归一层，兼容双重包裹）
    for key in [
        "questions",
        "segments",
        "items",
        "results",
        "result",
        "data",
        "题目",
        "题列表",
    ] {
        if let Some(inner) = v.get(key) {
            if let Some(segs) = coerce_segments(inner) {
                return Some(segs);
            }
        }
    }
    // 单题对象（漏了数组包裹）
    if let Ok(seg) = serde_json::from_value::<Segment>(v.clone()) {
        return Some(vec![seg]);
    }
    // 以序号/页码为键的 map：{"1": {...}, "2": {...}}
    if let Some(obj) = v.as_object() {
        if !obj.is_empty() {
            let vals: Vec<Segment> = obj
                .values()
                .filter_map(|x| serde_json::from_value::<Segment>(x.clone()).ok())
                .collect();
            if vals.len() == obj.len() {
                return Some(vals);
            }
        }
    }
    None
}

/// 结构化输出也可能被模型包壳（`{"result": {...}}` 之类）：命中常见键则剥一层再解析。
fn unwrap_envelope(v: &serde_json::Value) -> serde_json::Value {
    for key in ["result", "data", "question", "output", "json", "结构化"] {
        if let Some(inner) = v.get(key) {
            if inner.is_object() {
                return inner.clone();
            }
        }
    }
    v.clone()
}

/// 去掉分段文本里的页标头行（"===== 第 n 页 ====="）。
fn strip_page_headers(text: &str) -> String {
    text.lines()
        .filter(|l| parse_page_header(l.trim()).is_none())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 模型是否把题目「概括丢了」：输出正文相对转写原文严重缩水，或出现了
/// 模型自行编造的占位话术（真实转写里基本不会出现这些字样）。
fn looks_compressed(seg_text: &str, body: &str, answer: &str) -> bool {
    const PLACEHOLDER_WORDS: [&str; 4] = ["原题小问待补充", "小问待补充", "题目略", "内容略"];
    if PLACEHOLDER_WORDS.iter().any(|w| body.contains(w)) {
        return true;
    }
    let src_n = strip_page_headers(seg_text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();
    if src_n < 40 {
        return false; // 短题不做检查（正文本来就可能比转写短：去题号/分值等）
    }
    // 题干+答案合计比对：转写含长证明/解析时答案在 answer_markdown 里，
    // 只比题干会把正确分离的长解答题误判为压缩。
    let out_n = body
        .chars()
        .chain(answer.chars())
        .filter(|c| !c.is_whitespace())
        .count();
    // 阈值放宽到 1/4：只抓「概括成一句话、小问整段丢失」级别的严重缩水。
    out_n * 4 < src_n
}

/// 结构化单题（OCR 与 LaTeX 两条管线共用）：
/// 1. 正常调用；输出被「概括压缩」时带警告重试一次；
/// 2. 重试仍不行 → Err，调用方退回「原始转写直用」兜底，保证题干永不丢失。
fn structure_segment(
    client: &LlmClient,
    model: &str,
    msgs: &[Message],
    seg_text: &str,
) -> Result<StructuredQuestion> {
    let st = client.chat_json(model, msgs)?;
    let draft: StructuredQuestion = serde_json::from_value(unwrap_envelope(&st))
        .map_err(|_| anyhow::anyhow!("结构化输出格式不符"))?;
    if !looks_compressed(seg_text, &draft.body_markdown, &draft.answer_markdown) {
        return Ok(draft);
    }
    // 重试：把警告附在用户消息末尾（vision 消息同样追加到文本部分）
    let mut retry_msgs: Vec<Message> = Vec::with_capacity(msgs.len());
    let warn = "\n\n【警告】你上一次的输出把题目内容概括丢失了（题干+答案合计长度远小于原文，或含自行编造的占位文字）。body_markdown 必须逐字完整包含转写的全部题目内容（含所有小问），原文已有的答案/证明逐字放入 answer_markdown，两者合计不得概括、缩写、省略，不得写任何占位文字。请重新输出完整 JSON。";
    for m in msgs {
        retry_msgs.push(Message::text(
            "user",
            &format!("{}{warn}", m.text_content()),
        ));
    }
    let st2 = client.chat_json(model, &retry_msgs)?;
    let draft2: StructuredQuestion = serde_json::from_value(unwrap_envelope(&st2))
        .map_err(|_| anyhow::anyhow!("重试的结构化输出格式不符"))?;
    if looks_compressed(seg_text, &draft2.body_markdown, &draft2.answer_markdown) {
        anyhow::bail!("结构化输出仍不完整（疑似概括/丢失小问）");
    }
    Ok(draft2)
}

/// 行首题号起始标记的匹配长度（字符数）："第3题…" / "3、…" / "3. …" / "3．…" /
/// "【3】…" / "[3] …"。LaTeX 源码按 `\section` 等结构命令另行判断。
/// 不匹配返回 None。
fn question_number_prefix_len(line: &str) -> Option<usize> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    if chars.first() == Some(&'第') {
        i = 1;
        let start = i;
        while i < chars.len()
            && (chars[i].is_ascii_digit() || "一二三四五六七八九十百".contains(chars[i]))
        {
            i += 1;
        }
        if i == start {
            return None;
        }
        return (chars.get(i) == Some(&'题')).then_some(i + 1);
    }
    if matches!(chars.first(), Some('【') | Some('[')) {
        let close = if chars[0] == '【' { '】' } else { ']' };
        i = 1;
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == start || chars.get(i) != Some(&close) {
            return None;
        }
        return Some(i + 1);
    }
    // 1~3 位数字 + 分隔符
    let start = i;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    let ndigits = i - start;
    if ndigits == 0 || ndigits > 3 {
        return None;
    }
    if i < chars.len() && matches!(chars[i], '、' | '.' | '．' | ':' | '：' | ')' | '）') {
        return Some(i + 1);
    }
    None
}

/// 解析 "===== 第 n 页 =====" 页标头，返回页码。
fn parse_page_header(line: &str) -> Option<u32> {
    let t = line.trim_matches('=').trim();
    let s = t.strip_prefix("第")?.trim_start();
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let rest = &s[digits.len()..];
    if rest.trim_start().starts_with('页') {
        digits.parse().ok()
    } else {
        None
    }
}

/// LaTeX 源码里一题开始的结构命令。
fn looks_like_latex_boundary(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("\\section")
        || t.starts_with("\\subsection")
        || t.starts_with("\\begin{problem}")
        || t.starts_with("\\begin{exercise}")
        || t.starts_with("\\begin{question}")
}

fn make_segment(lines: &[String], page: Option<u32>, no: u32) -> Segment {
    let text = lines.join("\n");
    Segment {
        no,
        text: text.clone(),
        has_figure: text.contains("[FIGURE]"),
        page,
    }
}

/// LLM 分段失败时的规则兜底：按行首题号标记切分。
/// 精度低于 LLM 分段（不认识无编号题目、可能把 "(1)" 小问误判为题界），
/// 仅保证转写成果不因一次 LLM 失常而全部作废。
fn heuristic_segments(joined: &str) -> Vec<Segment> {
    let mut chunks: Vec<(Vec<String>, Option<u32>)> = Vec::new();
    let mut cur_page: Option<u32> = None;
    let mut cur: Vec<String> = Vec::new();
    let mut saw_marker = false;
    for line in joined.lines() {
        let trimmed = line.trim();
        if let Some(page) = parse_page_header(trimmed) {
            cur_page = Some(page);
            continue;
        }
        let is_marker =
            question_number_prefix_len(trimmed).is_some() || looks_like_latex_boundary(trimmed);
        if is_marker {
            if saw_marker && !cur.is_empty() {
                chunks.push((std::mem::take(&mut cur), cur_page));
            } else {
                cur.clear(); // 题号前的前言（试卷标题等）丢弃
            }
            saw_marker = true;
        }
        cur.push(line.to_string());
    }
    if !cur.is_empty() {
        chunks.push((cur, cur_page));
    }
    // 一个标记都没找到：整篇作为一题（结构化阶段再拆），聊胜于无
    if chunks.is_empty() && !saw_marker {
        let all: Vec<String> = joined.lines().map(|l| l.to_string()).collect();
        if !all.is_empty() {
            chunks.push((all, None));
        }
    }
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, (lines, page))| make_segment(&lines, page, i as u32 + 1))
        .collect()
}

/// JSON 预览：解析失败时附进错误信息，便于排查模型到底返回了什么形态。
fn preview_json(v: &serde_json::Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 200 {
        s.chars().take(200).collect::<String>() + "…"
    } else {
        s
    }
}

#[derive(Debug, serde::Deserialize)]
struct StructuredQuestion {
    body_markdown: String,
    #[serde(default)]
    answer_markdown: String,
    #[serde(default)]
    answer_from_source: bool,
    qtype: Option<String>,
    chapter: Option<String>,
    #[serde(default)]
    knowledge: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    difficulty: Option<i32>,
    score: Option<f64>,
    /// 图形区域（相对坐标 0-1，[x1, y1, x2, y2]，左上原点）；含图题由视觉模型给出，v0.27.8
    #[serde(default)]
    figure_bbox: Option<[f64; 4]>,
}

/// 去掉题目前导的原始序号（`3.`、`12、`、`（2）`、`第5题：`、`【3】`、`**3.**`、`### 3.` 等）。
/// Markdown 装饰（井号标题、加粗/斜体）会一并剥掉，但只剥**一个**序号，
/// 避免误伤正文里的小问编号（`(1) (2) 两问` → `(2) 两问`）；
/// 小数（如 1.5）与时间（如 12:30）不剥。
pub fn strip_leading_number(input: &str) -> &str {
    strip_one_number(input.trim_start()).trim_start()
}

/// 去掉题目前导的分数标注：`(20分)`、`（20 分）`、`(10 points)`、`【满分 20 分】` 等，
/// 连同左右括号一起剥掉（分数只保留在 frontmatter 的 score 字段，不进正文）。
pub fn strip_leading_score(input: &str) -> &str {
    let t = input.trim_start();
    // Markdown 加粗/斜体包裹的分数：`**（20分）** 讨论…`
    for w in ["**", "*"] {
        if let Some(inner_rest) = t.strip_prefix(w) {
            if let Some(close) = inner_rest.find(w) {
                let inner = &inner_rest[..close];
                let after = &inner_rest[close + w.len()..];
                if match_score_token(inner)
                    .map(|r| r.is_empty())
                    .unwrap_or(false)
                    && (after.is_empty() || after.starts_with([' ', '\t', '\n']))
                {
                    return after.trim_start();
                }
            }
        }
    }
    let rest = match_score_token(t).unwrap_or(t);
    let rest = rest.trim_start();
    // 分数标注常与题号残留的列表符号连用：`(20分) * 讨论…` → 再剥一个 `* `
    let rest = rest.strip_prefix("* ").map(str::trim_start).unwrap_or(rest);
    rest
}

/// 匹配「可选左括号 + 可选前缀词（满分/本题…）+ 数字 + 单位（分/points）+ 可选右括号」，
/// 命中返回剩余串，未命中返回 None。
fn match_score_token(t: &str) -> Option<&str> {
    let mut s = t.strip_prefix(['(', '（', '[', '【', '［']).unwrap_or(t);
    // 前缀词：后面必须跟着数字才生效（避免误伤「共轭复数」这类正文）
    for prefix in ["本小题", "本题", "总分为", "满分", "共"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let r2 = rest.trim_start();
            if scan_number(r2).is_some() {
                s = r2;
            }
            break;
        }
    }
    let after_num = scan_number(s)?;
    // 数字与单位之间的空白（含全角空格）
    let after_num = after_num.trim_start_matches(|c: char| c == '　' || c.is_whitespace());
    // 单位：分 / point(s)（大小写不敏感）
    let lower: String = after_num.chars().take(6).collect::<String>().to_lowercase();
    let unit_len = if lower.starts_with("points") {
        6
    } else if lower.starts_with("point") {
        5
    } else if after_num.starts_with('分') {
        3 // '分'.len_utf8()
    } else {
        return None;
    };
    let mut rest = &after_num[unit_len..];
    // 可选右括号（与左括号不成对也剥：OCR 常出现 `(20分】` 这类混搭）
    rest = rest
        .strip_prefix([')', '）', ']', '】', '］'])
        .unwrap_or(rest);
    Some(rest)
}

/// 剥一个非负十进制数（支持全角数字/全角小数点），返回剩余串；无数字返回 None。
fn scan_number(s: &str) -> Option<&str> {
    let mut seen_digit = false;
    let mut seen_dot = false;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        let is_digit = c.is_ascii_digit() || ('０'..='９').contains(&c);
        if is_digit {
            seen_digit = true;
            end = i + c.len_utf8();
            continue;
        }
        let is_dot = c == '.' || c == '．';
        if is_dot && seen_digit && !seen_dot {
            // 小数点后必须还有数字，否则点留给后面（「20. 讨论」不算小数）
            match s[i + c.len_utf8()..].chars().next() {
                Some(nc) if nc.is_ascii_digit() || ('０'..='９').contains(&nc) => {
                    seen_dot = true;
                    end = i + c.len_utf8();
                    continue;
                }
                _ => break,
            }
        }
        break;
    }
    if seen_digit {
        Some(&s[end..])
    } else {
        None
    }
}

/// 剥一层前导装饰 + 一个序号。返回剥掉后的串；没剥到时原样返回。
fn strip_one_number(t: &str) -> &str {
    // Markdown 标题：`### 3. 求解`（井号后必须有空白，避免误伤 `##公式` 这类正文）。
    // 标题只是装饰，后面可以继续套加粗/序号，故递归一层。
    {
        let hashes = t.chars().take_while(|&c| c == '#').count();
        if (1..=4).contains(&hashes) {
            let rest = &t[hashes..];
            if rest.starts_with([' ', '\t']) {
                let stripped = strip_one_number(rest.trim_start());
                if stripped.len() != rest.trim_start().len() {
                    return stripped;
                }
            }
        }
    }
    // Markdown 加粗/斜体包裹的题号：`**3.**`、`*12*`（内部须整体是序号，或纯数字）
    for w in ["**", "*"] {
        if let Some(after_open) = t.strip_prefix(w) {
            if let Some(close) = after_open.find(w) {
                let inner = &after_open[..close];
                let inner_is_marker = !inner.is_empty()
                    && (marker_end(inner) == Some(inner.len())
                        || (inner.chars().count() <= 3
                            && inner
                                .chars()
                                .all(|c| c.is_ascii_digit() || ('０'..='９').contains(&c))));
                if inner_is_marker {
                    let after = &after_open[close + w.len()..];
                    return after.trim_start_matches([' ', '\t', '\n', '.', '．', '、', '：', ':']);
                }
            }
        }
    }
    // 纯序号
    if let Some(end) = marker_end(t) {
        return t[end..].trim_start();
    }
    t
}

/// 解析开头的一个裸序号，返回其后第一个正文字符的字节偏移（吃掉尾部分隔符）。
/// 支持的形态：`第N题`（N 可为全角数字，"第"后/"题"前可有空格）、`（N）(N) 【N】 〔N〕 ［N］`、
/// `N. N、 N． N) N） N: N：`（1-3 位数字；`.`/`．` 后接数字视为小数，`:`/`：` 后接数字视为时间，均不剥）。
fn marker_end(t: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    if chars.is_empty() {
        return None;
    }
    let is_d = |c: char| c.is_ascii_digit() || ('０'..='９').contains(&c);
    // 尾部分隔符：空白、换行、点号、顿号、冒号
    let tail = |chars: &[(usize, char)], mut k: usize| -> usize {
        while k < chars.len()
            && matches!(
                chars[k].1,
                ' ' | '\t' | '\n' | '.' | '．' | '、' | '：' | ':'
            )
        {
            k += 1;
        }
        k
    };
    // 形式一：第 <数字> 题
    if chars[0].1 == '第' {
        let mut j = 1;
        while j < chars.len() && matches!(chars[j].1, ' ' | '\t') {
            j += 1;
        }
        let digits_start = j;
        while j < chars.len() && is_d(chars[j].1) {
            j += 1;
        }
        while j < chars.len() && matches!(chars[j].1, ' ' | '\t') {
            j += 1;
        }
        if j > digits_start && j < chars.len() && chars[j].1 == '题' {
            let k = tail(&chars, j + 1);
            return Some(chars.get(k).map_or(t.len(), |(i, _)| *i));
        }
        return None;
    }
    // 形式二：括号类 （N）/ (N) / 【N】 / 〔N〕 / ［N］
    for (open, close) in [
        ('（', '）'),
        ('(', ')'),
        ('【', '】'),
        ('〔', '〕'),
        ('［', '］'),
    ] {
        if chars[0].1 == open {
            let mut j = 1;
            while j < chars.len() && is_d(chars[j].1) {
                j += 1;
            }
            if j > 1 && j < chars.len() && chars[j].1 == close {
                let k = tail(&chars, j + 1);
                return Some(chars.get(k).map_or(t.len(), |(i, _)| *i));
            }
            return None;
        }
    }
    // 形式三：N<sep>（1-3 位数字）
    let mut j = 0;
    while j < chars.len() && is_d(chars[j].1) {
        j += 1;
    }
    if (1..=3).contains(&j) && j < chars.len() {
        let c = chars[j].1;
        let next_digit = chars.get(j + 1).map_or(false, |(_, c)| is_d(*c));
        let is_decimal = matches!(c, '.' | '．') && next_digit;
        let is_time = matches!(c, ':' | '：') && next_digit;
        if !is_decimal && !is_time && matches!(c, '.' | '．' | '、' | ')' | '）' | ':' | '：') {
            let mut k = j + 1;
            while k < chars.len() && matches!(chars[k].1, ' ' | '\t' | '\n') {
                k += 1;
            }
            return Some(chars.get(k).map_or(t.len(), |(i, _)| *i));
        }
    }
    None
}

/// 结构化完成、写入 inbox 前的一道题（图片信息仅 OCR 路径有）。
struct PendingDraft {
    id: String,
    body: String, // 不含答案，已去前导序号
    answer: String,
    /// 题目首次出现的页码（1 起，OCR 路径；LaTeX 路径无页码为 None），报告用
    page: Option<u32>,
    qtype: Option<String>,
    chapter: Option<String>,
    /// 导入时用户选择的题目来源（导入页必填，整批统一）
    source: Option<String>,
    /// 来源详细说明（除「其它」外必填），随 frontmatter 的 source_detail 入库
    source_detail: Option<String>,
    knowledge: Vec<String>,
    keywords: Vec<String>,
    difficulty: Option<i32>,
    score: Option<f64>,
    has_images: bool,
    has_tikz: bool,
    answer_ai_generated: bool,
    /// OCR 路径的原页图片：(文件名, 页面在 pages 里的下标, 图形区域裁剪框)。
    /// 第三元为结构化模型给出的 [x1,y1,x2,y2] 相对坐标（0-1），None 表示按整页存。
    image: Option<(String, usize, Option<[f64; 4]>)>,
    /// 语义查重疑似重复标记
    duplicate_of: Option<String>,
    duplicate_similarity: Option<f64>,
}

/// 语义查重：为待写草稿批量计算 embedding，与全库已有题目 + 本批已收题目比对。
/// - 相似度 ≥ 0.98：整题丢弃（自动去重），明细记入 errors；
/// - 0.80 ~ 0.98：保留进入待确认队列，但打上疑似重复标记，由人工确认；
/// - embedding 接口不可用时不阻断导入，仅记一条警告。
fn semantic_dedup(
    vault: &Vault,
    cfg: &LlmConfig,
    client: &LlmClient,
    job_id: &str,
    drafts: Vec<PendingDraft>,
    on_progress: &(impl Fn(ImportProgress) + Send + Sync),
    errors: &mut Vec<String>,
) -> (Vec<PendingDraft>, u32) {
    // 阈值可在设置中调整；非法值/乱序自动回落默认
    let mut drop_t = cfg.dedup_drop_threshold.unwrap_or(0.98) as f32;
    let mut flag_t = cfg.dedup_flag_threshold.unwrap_or(0.80) as f32;
    if !(0.5..=1.0).contains(&drop_t) {
        drop_t = 0.98;
    }
    if !(0.5..=1.0).contains(&flag_t) {
        flag_t = 0.80;
    }
    if flag_t >= drop_t {
        flag_t = (drop_t - 0.1).max(0.5);
    }
    if drafts.is_empty() {
        return (drafts, 0);
    }
    let progress = |msg: String| {
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "查重".into(),
            current: 0,
            total: drafts.len() as u32,
            message: msg,
            ..Default::default()
        });
    };
    let db = match vault.open_index() {
        Ok(db) => db,
        Err(e) => {
            errors.push(format!("语义查重跳过：打开索引失败：{e}"));
            return (drafts, 0);
        }
    };
    // 已有题目向量补算（增量，只算缺失的；成功后本批及以后的导入都能查到全库）
    if let Ok(missing) = db.missing_embeddings(cfg) {
        let n = missing.len();
        if n > 0 {
            progress(format!("语义查重准备：为 {n} 道已有题目补算向量…"));
            if let Err(e) = crate::embed::embed_missing(&db, cfg, |done, total| {
                on_progress(ImportProgress {
                    job_id: job_id.into(),
                    phase: "查重".into(),
                    current: done,
                    total,
                    message: format!("补算向量 {done}/{total}…"),
                    ..Default::default()
                });
            }) {
                errors.push(format!("语义查重：部分已有题目向量补算失败：{e}"));
            }
        }
    }
    let existing = match crate::similarity::SimilarityIndex::build(&db, cfg) {
        Ok(index) => index,
        Err(e) => {
            errors.push(format!("语义查重跳过：读取索引失败：{e}"));
            return (drafts, 0);
        }
    };
    // 与 embed_missing 同一双文本规则（v0.41.0）：etext 给 embedding，sig 给 LCS 通道
    let texts: Vec<(String, String)> = drafts
        .iter()
        .map(|d| {
            (
                crate::embed::clean_embed_text(&d.body),
                crate::embed::clean_sig_text(&d.body),
            )
        })
        .collect();
    let etexts: Vec<String> = texts.iter().map(|(e, _)| e.clone()).collect();
    let vectors = match client.embed(&etexts) {
        Ok(v) => v,
        Err(e) => {
            errors.push(format!(
                "语义查重跳过：embedding 接口调用失败（{e}）。如需自动去重请检查设置中的 embedding 模型与接口配置。"
            ));
            return (drafts, 0);
        }
    };
    if vectors.len() != drafts.len() {
        errors.push("语义查重跳过：embedding 返回数量与草稿数量不一致".into());
        return (drafts, 0);
    }
    // 全库与同批草稿都走候选召回；同批只匹配此前草稿，避免匹配自身或未来题目。
    let batch = crate::similarity::SimilarityIndex::from_rows(
        drafts
            .iter()
            .zip(&vectors)
            .zip(&texts)
            .map(|((d, v), (_, sig))| (d.id.clone(), v.clone(), sig.clone()))
            .collect(),
    );
    let mut bests: Vec<Option<(String, f32)>> = Vec::with_capacity(drafts.len());
    for (i, ((_, v), (_, qsig))) in drafts.iter().zip(&vectors).zip(&texts).enumerate() {
        let stored = existing
            .search(v, qsig, 1, None)
            .into_iter()
            .next()
            .map(|(j, score)| (existing.entry(j).0.to_string(), score));
        let prior = batch
            .search_before(v, qsig, i)
            .into_iter()
            .next()
            .map(|(j, score)| (batch.entry(j).0.to_string(), score));
        let best = stored
            .into_iter()
            .chain(prior)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        bests.push(best);
    }

    // ---- v0.41.1 LLM 终审（LLM-as-a-judge）：对进入 flag/drop 带的候选对做
    // same/variant/different 三分类；失败不阻断，回落原阈值判定 ----
    let judge_enabled = cfg.dedup_judge_enabled.unwrap_or(false) && !cfg.model.trim().is_empty();
    let draft_bodies: std::collections::HashMap<&str, &str> = drafts
        .iter()
        .map(|d| (d.id.as_str(), d.body.as_str()))
        .collect();
    let mut verdicts: Vec<Option<JudgeVerdict>> = vec![None; drafts.len()];
    if judge_enabled {
        let pairs: Vec<usize> = bests
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match b {
                Some((_, s)) if *s >= flag_t => Some(i),
                _ => None,
            })
            .collect();
        if !pairs.is_empty() {
            progress(format!("查重终审：LLM 判定 {} 对候选…", pairs.len()));
            let mut fail_count = 0u32;
            for (n, i) in pairs.iter().enumerate() {
                let (eid, _s) = bests[*i].as_ref().unwrap();
                let exist_body = if let Some(body) = draft_bodies.get(eid.as_str()) {
                    strip_answer_section(*body)
                } else {
                    match db.get_question(eid) {
                        Ok(Some(rec)) => strip_answer_section(&rec.doc.body),
                        _ => {
                            fail_count += 1;
                            continue;
                        }
                    }
                };
                let new_body = strip_answer_section(&drafts[*i].body);
                match judge_duplicate(client, &cfg.model, &new_body, &exist_body) {
                    Ok(v) => verdicts[*i] = Some(v),
                    Err(_) => fail_count += 1,
                }
                on_progress(ImportProgress {
                    job_id: job_id.into(),
                    phase: "查重".into(),
                    current: (n + 1) as u32,
                    total: pairs.len() as u32,
                    message: format!("查重终审 {}/{}…", n + 1, pairs.len()),
                    ..Default::default()
                });
            }
            if fail_count > 0 {
                errors.push(format!(
                    "查重 LLM 终审有 {fail_count} 对判定失败（接口错误或输出异常），这些对维持原相似度阈值判定"
                ));
            }
        }
    }

    // ---- 第二遍：按阈值 + 终审结论落地 ----
    let mut kept: Vec<PendingDraft> = Vec::new();
    let mut dropped = 0u32;
    for (i, (mut d, best)) in drafts.into_iter().zip(bests.into_iter()).enumerate() {
        match best {
            Some((id, s)) if s >= drop_t => {
                match verdicts[i] {
                    // 终审判不同：摘掉自动丢弃，放行进队列
                    Some(JudgeVerdict::Different) => {
                        errors.push(format!(
                            "查重终审：{}与题库题目 {id} 相似度 {:.0}%，LLM 判为不同题，已放行（题干开头：{}…）",
                            d.page.map(|p| format!("第 {p} 页 ")).unwrap_or_default(),
                            s * 100.0,
                            d.body.chars().take(30).collect::<String>()
                        ));
                        kept.push(d);
                    }
                    _ => {
                        dropped += 1;
                        errors.push(format!(
                            "已自动去重：{}与题库题目 {id} 相似度 {:.0}%，未导入{}（题干开头：{}…）",
                            d.page.map(|p| format!("第 {p} 页 ")).unwrap_or_default(),
                            s * 100.0,
                            if verdicts[i] == Some(JudgeVerdict::Same) { "（LLM 终审确认为重复）" } else { "" },
                            d.body.chars().take(30).collect::<String>()
                        ));
                    }
                }
            }
            Some((id, s)) if s >= flag_t => {
                match verdicts[i] {
                    Some(JudgeVerdict::Same) => {
                        // 终审确认重复：提升为自动去重
                        dropped += 1;
                        errors.push(format!(
                            "已自动去重：{}与题库题目 {id} 相似度 {:.0}%，LLM 终审确认为重复，未导入（题干开头：{}…）",
                            d.page.map(|p| format!("第 {p} 页 ")).unwrap_or_default(),
                            s * 100.0,
                            d.body.chars().take(30).collect::<String>()
                        ));
                    }
                    Some(JudgeVerdict::Different) => {
                        // 终审判不同：摘除疑似标记，不再打扰人工
                        errors.push(format!(
                            "查重终审：{}与题库题目 {id} 相似度 {:.0}%，LLM 判为不同题，已摘除疑似标记（题干开头：{}…）",
                            d.page.map(|p| format!("第 {p} 页 ")).unwrap_or_default(),
                            s * 100.0,
                            d.body.chars().take(30).collect::<String>()
                        ));
                        kept.push(d);
                    }
                    _ => {
                        // 无终审/低置信/变体：维持疑似标记，留人工确认
                        d.duplicate_of = Some(id);
                        d.duplicate_similarity = Some(s as f64);
                        kept.push(d);
                    }
                }
            }
            _ => kept.push(d),
        }
    }
    (kept, dropped)
}

#[derive(Debug, Clone, Serialize)]
pub struct SimilarityJudgeResult {
    pub relation: String,
    pub confidence: f64,
}

pub fn judge_similarity(
    cfg: &LlmConfig,
    body_a: &str,
    body_b: &str,
) -> Result<SimilarityJudgeResult> {
    let client = crate::llm::LlmClient::new(cfg.clone())?;
    let a = crate::embed::clean_embed_text(body_a);
    let b = crate::embed::clean_embed_text(body_b);
    let response = client.chat_json(&cfg.model, &[
        crate::llm::Message::text("system", "你是数学题库相似题评审。数学等价性优先于表面文字差异，部分小问重合不是同题。"),
        crate::llm::Message::text("user", &format!(
            "判断题目A和B：完全同题为same；修改数值条件或问法为variant；仅部分小问重合为partial；只有知识点相关为related；不同题为different。只输出JSON：{{\"relation\":\"same|variant|partial|related|different\",\"confidence\":0到1的小数}}\n\n题目A：\n{a}\n\n题目B：\n{b}"
        )),
    ])?;
    let relation = response["relation"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let relation = match relation.as_str() {
        "same" | "variant" | "partial" | "related" | "different" => relation,
        _ => bail!("LLM 终审返回未知关系: {relation}"),
    };
    let confidence = response["confidence"]
        .as_f64()
        .ok_or_else(|| anyhow::anyhow!("LLM 终审返回无效置信度"))?;
    Ok(SimilarityJudgeResult {
        relation,
        confidence: confidence.clamp(0.0, 1.0),
    })
}

/// v0.41.1 查重 LLM 终审结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JudgeVerdict {
    /// 同题（高置信）→ 自动去重
    Same,
    /// 变体（改了数值/条件/问法）→ 一律留人工（解析层并入 Unknown，保留枚举以明示三分类语义）
    #[allow(dead_code)]
    Variant,
    /// 不同题（高置信）→ 摘除疑似标记/放行
    Different,
    /// 无结论（低置信/解析失败）→ 维持原阈值判定
    Unknown,
}

/// 终审结论的高置信门槛：达到才足以推翻阈值判定，否则留人工。
const JUDGE_CONFIDENCE_MIN: f64 = 0.8;

/// 解析 LLM 终审 JSON：{"relation":"same"|"variant"|"different","confidence":0~1}。
/// 容忍大小写差异；缺字段/未知值 → Unknown（保守回落）。
fn parse_judge_verdict(v: &serde_json::Value) -> JudgeVerdict {
    let rel = v["relation"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let conf = v["confidence"].as_f64().unwrap_or(0.5);
    match rel.as_str() {
        "same" if conf >= JUDGE_CONFIDENCE_MIN => JudgeVerdict::Same,
        "different" if conf >= JUDGE_CONFIDENCE_MIN => JudgeVerdict::Different,
        // 低置信或变体：不足以自动处置
        _ => JudgeVerdict::Unknown,
    }
}

/// 题干部分：截掉答案节并限制长度（终审只比对题干，防答案差异干扰 + 控 token）。
fn strip_answer_section(body: &str) -> String {
    let stem = match body.find("\n## 答案") {
        Some(idx) => &body[..idx],
        None => body,
    };
    let max = stem
        .char_indices()
        .nth(1500)
        .map(|(i, _)| i)
        .unwrap_or(stem.len());
    stem[..max].trim().to_string()
}

/// v0.41.1 查重终审：LLM-as-a-judge 三分类（同题 / 变体 / 不同题）。
/// 单题对单题调用，temperature 由 chat_json 内部固定；失败向上传播（调用方计数回落）。
fn judge_duplicate(
    client: &crate::llm::LlmClient,
    model: &str,
    new_body: &str,
    exist_body: &str,
) -> Result<JudgeVerdict> {
    use crate::llm::Message;
    let system = "你是大学数学题库的去重评审。给定题目A（新导入）与题目B（题库已有），判断两者关系。数学等价性优先于表面文本差异。";
    let user = format!(
        "判定规则：\n\
         1. 题干、条件、所求完全一致（含数学等价：如 a+b 与 b+a、不同 LaTeX 宏写法、全半角差异）→ same\n\
         2. 同一道题但数值、条件或问法有改动 → variant\n\
         3. 仅知识点或措辞相近，题目本身不同 → different\n\n\
         只输出 JSON：{{\"relation\":\"same\"|\"variant\"|\"different\",\"confidence\":0到1之间的小数}}\n\
         （confidence 低于 0.8 时按留待人工处理，请如实评估）\n\n\
         题目A（新导入）：\n{new_body}\n\n题目B（题库已有）：\n{exist_body}"
    );
    let v = client.chat_json(
        model,
        &[
            Message::text("system", system),
            Message::text("user", &user),
        ],
    )?;
    Ok(parse_judge_verdict(&v))
}

/// 把页码/题号列表格式化成报告用短文本："1、2、3" 或 "1、2、…等 50 页"。
fn list_nums(nums: &[u32]) -> String {
    const CAP: usize = 20;
    let mut s: Vec<String> = nums.iter().take(CAP).map(|n| n.to_string()).collect();
    if nums.len() > CAP {
        s.push(format!("…等 {} 个", nums.len()));
    }
    s.join("、")
}

/// 章节名归一化：全角斜杠转半角、各层去空白，"多元函数微分学 / 偏导数" → "多元函数微分学/偏导数"。
/// 层级用 "/" 分隔（前端章节树与检索前缀匹配都依赖这个格式）。
pub fn normalize_chapter(c: &str) -> String {
    c.replace('／', "/")
        .split('/')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// 把一道草稿写入 inbox 的 q_<id> 目录。
fn write_draft(batch_dir: &Path, draft: &PendingDraft, pages: &[PathBuf]) -> Result<()> {
    let full_body = if draft.answer.trim().is_empty() {
        draft.body.clone()
    } else {
        format!("{}\n\n## 答案\n\n{}", draft.body, draft.answer)
    };
    let meta = QuestionMeta {
        id: draft.id.clone(),
        qtype: draft.qtype.clone(),
        source: draft.source.clone(),
        source_detail: draft.source_detail.clone(),
        chapter: draft
            .chapter
            .as_deref()
            .map(normalize_chapter)
            .filter(|s| !s.is_empty()),
        knowledge: draft.knowledge.clone(),
        difficulty: draft.difficulty,
        score: draft.score,
        keywords: draft.keywords.clone(),
        has_images: draft.has_images,
        has_tikz: draft.has_tikz,
        answer_ai_generated: draft.answer_ai_generated,
        duplicate_of: draft.duplicate_of.clone(),
        duplicate_similarity: draft.duplicate_similarity,
        created: Some(today()),
        updated: Some(today()),
        ..Default::default()
    };
    let doc = QuestionDoc {
        meta,
        body: full_body,
    };
    let qdir = batch_dir.join(format!("q_{}", draft.id));
    fs::create_dir_all(&qdir)?;
    fs::write(qdir.join("question.md"), frontmatter::render_question(&doc))?;
    if let Some((name, idx, bbox)) = &draft.image {
        if let Some(src) = pages.get(*idx) {
            save_question_image(src, qdir.join(name), *bbox);
        }
    }
    Ok(())
}

/// 校验模型给出的图形区域框（相对坐标 0-1，[x1,y1,x2,y2]，左上原点），
/// 返回像素级 (x, y, w, h)。框必须坐标有序、面积占比在 0.5%~100% 之间
/// （太小基本是误检）；坐标轻微越界直接收拢，NaN/inf 拒绝。不合格返回 None。
fn figure_crop_rect(bbox: [f64; 4], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    if w == 0 || h == 0 || !bbox.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (a, b, c, d) = (bbox[0], bbox[1], bbox[2], bbox[3]);
    let x1 = a.min(c).clamp(0.0, 1.0);
    let y1 = b.min(d).clamp(0.0, 1.0);
    let x2 = a.max(c).clamp(0.0, 1.0);
    let y2 = b.max(d).clamp(0.0, 1.0);
    let area = (x2 - x1) * (y2 - y1);
    if !(0.005..=1.0).contains(&area) {
        return None;
    }
    let px = (x1 * w as f64).round() as u32;
    let py = (y1 * h as f64).round() as u32;
    let pw = ((x2 - x1) * w as f64).round() as u32;
    let ph = ((y2 - y1) * h as f64).round() as u32;
    if px >= w || py >= h {
        return None;
    }
    Some((px, py, pw.min(w - px).max(1), ph.min(h - py).max(1)))
}

/// 存题目配图：有合法裁剪框则按框从书页图裁出图形区域（v0.27.8，替代整页照搬），
/// 无框或任何一步失败都退回整页复制，保证题目至少有原页图可核对。
fn save_question_image(src: &Path, dest: PathBuf, bbox: Option<[f64; 4]>) {
    let cropped = bbox.and_then(|b| {
        let img = image::open(src).ok()?;
        let (x, y, w, h) = figure_crop_rect(b, img.width(), img.height())?;
        Some(img.crop_imm(x, y, w, h))
    });
    let ok = match cropped {
        Some(img) => img.save(&dest).is_ok(),
        None => false,
    };
    if !ok {
        let _ = fs::copy(src, dest);
    }
}

// ---------- LaTeX 源码导入 ----------

const LATEX_SEGMENT_PROMPT: &str = r#"下面是 LaTeX 源码（可能由多个片段拼接）。
请切分出所有独立的题目（例题/习题/试题），输出 JSON 数组，每个元素：
{"no": <序号从1开始>, "text": "<该题完整 LaTeX 源码，保留原有命令>", "has_figure": <bool, 是否含 tikzpicture/picture 环境或 \includegraphics>}
要求：不遗漏任何题目；同一题的小问属于同一题；与题目无关的文档排版命令忽略；只输出 JSON。"#;

const LATEX_STRUCTURE_PROMPT: &str = r#"请把下面的 LaTeX 题目整理为题仓结构化数据，输出 JSON：
{
  "body_markdown": "<题目正文 Markdown：数学公式保留 $...$ / $$...$$ LaTeX 写法；enumerate/itemize 转为 Markdown 列表；tikzpicture 环境原样包入 ```tikz 代码块；\includegraphics 处替换为 [FIGURE]>",
  "answer_markdown": "<参考答案 Markdown：solution/answer 环境内容原样转换；仅当原文已含答案时保留，否则留空字符串>",
  "answer_from_source": <bool, 答案是否来自原文>,
  "qtype": "<选择|填空|判断|计算|证明|简答|综合 之一>",
  "chapter": "<所属章节，格式：一级章节/二级主题（如 多元函数微分学/偏导数）；无明确二级主题时只写一级章节>",
  "knowledge": [<至多5个知识点>],
  "keywords": [<至多5个关键词>],
  "difficulty": <1-5 的整数>,
  "score": <分值，无法判断则 null>
}
注意：body_markdown 不要包含答案；只输出 JSON。同一文档里相同层级的中文名必须一致。
公式格式：行内用 $...$；普通行间公式用 $$...$$；align/align*/alignat/gather/multline 等独立显示环境必须用 \[...\] 包裹，禁止用 $$...$$ 包裹；删除 \displaylimits。
关键：body_markdown 必须完整包含题目源文的全部内容（含所有小问），不得概括或省略。"#;

/// 按行切分大源码为不超过 max_chars 的块（模型上下文限制）。
pub fn chunk_text(src: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for line in src.lines() {
        if cur.len() + line.len() + 1 > max_chars && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.trim().is_empty() {
        chunks.push(cur);
    }
    chunks
}

/// 读取并合并 .tex 来源：单文件，或文件夹内全部 .tex（按文件名排序，\newpage 分隔）。
fn read_latex_source(path: &Path) -> Result<String> {
    let files: Vec<PathBuf> = if path.is_dir() {
        let mut v: Vec<PathBuf> = fs::read_dir(path)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("tex"))
            .collect();
        v.sort();
        v
    } else {
        vec![path.to_path_buf()]
    };
    anyhow::ensure!(!files.is_empty(), "未找到 .tex 文件");
    let mut src = String::new();
    for f in &files {
        src.push_str(&fs::read_to_string(f).with_context(|| format!("读取 {:?} 失败", f))?);
        src.push_str("\n\\newpage\n");
    }
    Ok(src)
}

/// LaTeX 源码导入：合并 → 分块分段 → 逐题结构化 → inbox。
/// 图片处理为 TODO：\includegraphics 先以 [FIGURE] 占位，源图提取后续版本支持。
pub fn run_latex_import(
    job_id: &str,
    vault: &Vault,
    cfg: &LlmConfig,
    tex_path: &Path,
    // v0.23.0 不导入例题（同 run_import）
    skip_examples: bool,
    cancel: &std::sync::atomic::AtomicBool,
    pause: &std::sync::atomic::AtomicBool,
    chapters: Option<Vec<String>>,
    // 导入页必填的题目来源（同 run_import）
    source: Option<String>,
    source_detail: Option<String>,
    force_chapter: Option<String>,
    on_progress: impl Fn(ImportProgress) + Send + Sync,
) -> Result<ImportReport> {
    let client = LlmClient::new(cfg.clone())?;
    let ch_prompt = chapter_prompt_section(chapters.as_deref());
    let src = read_latex_source(tex_path)?;

    on_progress(ImportProgress {
        job_id: job_id.into(),
        phase: "分段".into(),
        current: 0,
        total: 0,
        message: format!("LaTeX 源码 {} 字符，正在分段…", src.len()),
        ..Default::default()
    });

    let chunks = chunk_text(&src, 20000);
    let mut segments: Vec<Segment> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for (ci, chunk) in chunks.iter().enumerate() {
        check_cancel(cancel)?;
        wait_if_paused(pause, cancel)?;
        match client.chat_json(
            &cfg.model,
            &[Message::text("user", &format!(
                "{}{}\n\n源码片段 {}/{}\n\n{}",
                LATEX_SEGMENT_PROMPT,
                if skip_examples { "\n另外：\\begin{example} 等例题环境、以及以「例 3.1」「例2、」题号开头的讲解性例题不要纳入输出，只保留习题/试题。" } else { "" },
                ci + 1,
                chunks.len(),
                chunk
            ))],
        ) {
            Ok(v) => {
                match coerce_segments(&v) {
                    Some(parsed) => segments.extend(parsed),
                    None => {
                        errors.push(format!(
                            "片段 {} 分段输出无法解析，已按题号规则兜底（模型返回：{}）",
                            ci + 1,
                            preview_json(&v)
                        ));
                        segments.extend(heuristic_segments(chunk));
                    }
                }
            }
            Err(e) => {
                errors.push(format!("片段 {} 分段失败（{e}），已按题号规则兜底", ci + 1));
                segments.extend(heuristic_segments(chunk));
            }
        }
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "分段".into(),
            current: ci as u32 + 1,
            total: chunks.len() as u32,
            message: format!("分段 {}/{}…", ci + 1, chunks.len()),
            ..Default::default()
        });
    }
    // v0.23.0 例题过滤（LaTeX：example 环境 + 题号规则兜底）
    if skip_examples {
        let before = segments.len();
        let mut dropped_nos: Vec<u32> = Vec::new();
        segments.retain(|s| {
            let keep = !s.text.contains("\\begin{example}") && !looks_like_example(&s.text);
            if !keep {
                dropped_nos.push(s.no);
            }
            keep
        });
        let dropped = before - segments.len();
        if dropped > 0 {
            errors.push(format!(
                "按「不导入例题」过滤 {dropped} 道例题（题号 {}）",
                list_nums(&dropped_nos)
            ));
        }
    }
    let seg_total = segments.len() as u32;

    let batch_dir = vault.inbox_dir().join(format!(
        "batch-latex-{}-{}",
        today().replace('-', ""),
        &job_id[..job_id.len().min(8)]
    ));
    fs::create_dir_all(&batch_dir)?;

    let mut drafts: Vec<PendingDraft> = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        if seg.text.trim().is_empty() {
            continue;
        }
        wait_if_paused(pause, cancel)?;
        on_progress(ImportProgress {
            job_id: job_id.into(),
            phase: "结构化".into(),
            current: i as u32 + 1,
            total: seg_total,
            message: format!("结构化第 {} 题…", i + 1),
            snippet: Some(seg.text.chars().take(120).collect()),
            ..Default::default()
        });
        let msgs = [Message::text(
            "user",
            &format!(
                "{LATEX_STRUCTURE_PROMPT}\n\n{ch_prompt}\n\nLaTeX 题目：\n{}",
                seg.text
            ),
        )];
        let draft: StructuredQuestion =
            match structure_segment(&client, &cfg.model, &msgs, &seg.text) {
                Ok(d) => d,
                Err(e) => {
                    errors.push(format!(
                        "第 {} 题{}结构化不完整（{e}），已保留原始转写全文",
                        seg.no,
                        seg.page
                            .map(|p| format!("（第 {p} 页）"))
                            .unwrap_or_default()
                    ));
                    StructuredQuestion {
                        body_markdown: strip_leading_number(strip_page_headers(&seg.text).trim())
                            .to_string(),
                        answer_markdown: String::new(),
                        answer_from_source: true,
                        qtype: None,
                        chapter: None,
                        knowledge: Vec::new(),
                        keywords: Vec::new(),
                        difficulty: None,
                        score: None,
                        figure_bbox: None,
                    }
                }
            };

        let id = new_question_id();
        // 去掉题目前导的原始序号（题号由题库/组卷统一生成）
        let mut body = crate::ocr::normalize_ocr_math(&strip_leading_score(strip_leading_number(
            draft.body_markdown.trim(),
        )));
        // 只对原文已含答案的题目转写答案；原文无答案的题目留空，不自动生成。
        let answer = crate::ocr::normalize_ocr_math(draft.answer_markdown.trim());
        let answer_ai_flag = !draft.answer_from_source && !answer.is_empty();
        let has_tikz = body.contains("```tikz") || seg.text.contains("tikzpicture");
        if seg.has_figure && !body.contains("[FIGURE]") {
            body.push_str("\n\n[FIGURE]");
        }
        drafts.push(PendingDraft {
            id,
            body,
            answer,
            page: seg.page,
            qtype: draft.qtype.filter(|s| !s.is_empty()),
            chapter: force_chapter
                .clone()
                .or_else(|| constrain_chapter(draft.chapter, chapters.as_deref())),
            source: source.clone(),
            source_detail: source_detail.clone(),
            knowledge: draft.knowledge.into_iter().take(5).collect(),
            keywords: draft.keywords.into_iter().take(5).collect(),
            difficulty: draft.difficulty.map(|d| d.clamp(1, 5)),
            score: draft.score,
            has_images: false, // LaTeX 源图提取 TODO
            has_tikz,
            answer_ai_generated: answer_ai_flag,
            image: None,
            duplicate_of: None,
            duplicate_similarity: None,
        });
    }

    check_cancel(cancel)?;
    wait_if_paused(pause, cancel)?;
    let (drafts, duplicates) = semantic_dedup(
        vault,
        cfg,
        &client,
        job_id,
        drafts,
        &on_progress,
        &mut errors,
    );
    let no_pages: Vec<PathBuf> = Vec::new();
    let mut count = 0u32;
    for d in &drafts {
        write_draft(&batch_dir, d, &no_pages)?;
        count += 1;
    }

    on_progress(ImportProgress {
        job_id: job_id.into(),
        phase: "完成".into(),
        current: seg_total,
        total: seg_total,
        message: format!("完成：{count} 题进入待确认队列"),
        ..Default::default()
    });
    Ok(ImportReport {
        job_id: job_id.into(),
        pages: chunks.len() as u32,
        questions: count,
        duplicates,
        batch_dir: batch_dir.to_string_lossy().to_string(),
        errors,
    })
}

// ---------- inbox 队列 ----------

#[derive(Debug, Clone, Serialize)]
pub struct InboxItem {
    pub batch: String,
    pub question_id: String,
    pub qtype: Option<String>,
    pub chapter: Option<String>,
    pub difficulty: Option<i32>,
    pub source: Option<String>,
    pub source_detail: Option<String>,
    pub has_images: bool,
    /// 导入语义查重：与题库中某已有题的相似度（≥0.80 才有值，≥0.98 的题不会进队列）
    pub similarity: Option<f64>,
    /// 疑似重复时，题库中匹配的那道题的 id（前端并排预览用）
    pub duplicate_of: Option<String>,
    pub snippet: String,
}

/// math-safe 截断（与 db.rs list_body 同一不变量，v0.10.10）：截断后若 `$` 数为奇数，
/// 把最后一个未配对 `$` 连同其半截公式一并丢弃——否则 remark-math 配对失败，
/// 整段公式在列表里退化成红色/原始文本。
pub fn truncate_math_safe(text: &str, max_chars: usize) -> String {
    #[derive(Clone, Copy)]
    enum Mode {
        InlineDollar,
        DisplayDollar,
        Bracket,
        Paren,
    }

    fn escaped(s: &str, idx: usize) -> bool {
        let bytes = s.as_bytes();
        let mut n = 0;
        let mut j = idx;
        while j > 0 && bytes[j - 1] == b'\\' {
            n += 1;
            j -= 1;
        }
        n % 2 == 1
    }

    let end = text
        .char_indices()
        .nth(max_chars)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let prefix = &text[..end];
    let mut open: Option<(Mode, usize)> = None;
    let mut i = 0;
    while i < prefix.len() {
        let rest = &prefix[i..];
        let step = match open {
            Some((Mode::DisplayDollar, _)) => {
                if rest.starts_with("$$") {
                    open = None;
                    2
                } else {
                    rest.chars().next().map(char::len_utf8).unwrap_or(1)
                }
            }
            Some((Mode::Bracket, _)) => {
                if rest.starts_with("\\]") {
                    open = None;
                    2
                } else {
                    rest.chars().next().map(char::len_utf8).unwrap_or(1)
                }
            }
            Some((Mode::Paren, _)) => {
                if rest.starts_with("\\)") {
                    open = None;
                    2
                } else {
                    rest.chars().next().map(char::len_utf8).unwrap_or(1)
                }
            }
            Some((Mode::InlineDollar, _)) => {
                if rest.starts_with('$') && !escaped(prefix, i) {
                    open = None;
                    1
                } else {
                    rest.chars().next().map(char::len_utf8).unwrap_or(1)
                }
            }
            None => {
                if rest.starts_with("$$") {
                    open = Some((Mode::DisplayDollar, i));
                    2
                } else if rest.starts_with("\\[") {
                    open = Some((Mode::Bracket, i));
                    2
                } else if rest.starts_with("\\(") {
                    open = Some((Mode::Paren, i));
                    2
                } else if rest.starts_with('$') && !escaped(prefix, i) {
                    open = Some((Mode::InlineDollar, i));
                    1
                } else {
                    rest.chars().next().map(char::len_utf8).unwrap_or(1)
                }
            }
        };
        i += step;
    }
    match open {
        Some((_, start)) => prefix[..start].trim_end().to_string(),
        None => prefix.to_string(),
    }
}

pub fn list_inbox(vault: &Vault) -> Result<Vec<InboxItem>> {
    let mut items = Vec::new();
    let inbox = vault.inbox_dir();
    for batch in fs::read_dir(&inbox)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
    {
        let batch_path = batch.path();
        if !batch_path.is_dir() {
            continue;
        }
        for q in fs::read_dir(&batch_path)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
        {
            let md = q.path().join("question.md");
            let Ok(text) = fs::read_to_string(&md) else {
                continue;
            };
            let Ok(doc) = frontmatter::parse_question(&text) else {
                continue;
            };
            // 旧批次可能残留前导题号，展示时统一剥掉（入库文件内容不受影响）。
            // 换行转空格 + math-safe 截断：snippet 里被掐断的公式不能留奇数个 $，
            // 否则整个列表行公式退化成原始文本（v0.26.6 修复）
            let stripped = strip_leading_number(doc.body.trim());
            let flattened: String = stripped.replace('\n', " ");
            let body: String = truncate_math_safe(&flattened, 200);
            items.push(InboxItem {
                batch: batch.file_name().to_string_lossy().to_string(),
                question_id: doc.meta.id,
                qtype: doc.meta.qtype,
                chapter: doc.meta.chapter,
                difficulty: doc.meta.difficulty,
                source: doc.meta.source,
                source_detail: doc.meta.source_detail,
                has_images: q.path().join("img1.png").exists(),
                similarity: doc.meta.duplicate_similarity,
                duplicate_of: doc.meta.duplicate_of,
                snippet: body.chars().filter(|c| *c != '\n').collect(),
            });
        }
    }
    items.sort_by(|a, b| {
        b.batch
            .cmp(&a.batch)
            .then(a.question_id.cmp(&b.question_id))
    });
    Ok(items)
}

/// 待确认队列整批相似度检测的单题结果（入库前与题库现有题目的最佳匹配）。
#[derive(Debug, Clone, Serialize)]
pub struct InboxSimResult {
    pub batch: String,
    pub question_id: String,
    /// 与题库中最佳匹配题的余弦相似度；题库无索引时为 None
    pub score: Option<f64>,
    /// 最佳匹配题的 id
    pub match_id: Option<String>,
    /// 最佳匹配题所在章节（展示用）
    pub match_chapter: Option<String>,
    /// 最佳匹配题正文摘录（悬浮提示用）
    pub match_excerpt: Option<String>,
}

/// 确认入题库：移动 inbox/<batch>/q_<id> → questions/<chapter>/<id>。
pub fn accept_inbox_item(
    vault: &Vault,
    batch: &str,
    question_id: &str,
    chapter_override: Option<&str>,
) -> Result<PathBuf> {
    let src = vault
        .inbox_dir()
        .join(batch)
        .join(format!("q_{question_id}"));
    if !src.is_dir() {
        anyhow::bail!("inbox 中找不到该题：{batch}/q_{question_id}");
    }
    // 读取 frontmatter 决定章节目录
    let chapter = chapter_override
        .map(|s| s.to_string())
        .or_else(|| {
            fs::read_to_string(src.join("question.md"))
                .ok()
                .and_then(|t| frontmatter::parse_question(&t).ok())
                .and_then(|d| d.meta.chapter)
        })
        .unwrap_or_else(|| "未分类".into());
    let safe_chapter: String = chapter
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let dst = vault.questions_dir().join(safe_chapter).join(question_id);
    fs::create_dir_all(dst.parent().unwrap())?;
    if dst.exists() {
        fs::remove_dir_all(&dst)?;
    }
    fs::rename(&src, &dst)?;
    // 更新正文中的图片相对路径不变（./img1.png 仍在同文件夹）
    Ok(dst)
}

pub fn discard_inbox_item(vault: &Vault, batch: &str, question_id: &str) -> Result<()> {
    let src = vault
        .inbox_dir()
        .join(batch)
        .join(format!("q_{question_id}"));
    if src.is_dir() {
        fs::remove_dir_all(&src)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contiguous_runs_merge_and_split() {
        assert_eq!(contiguous_runs(&[]), vec![]);
        assert_eq!(contiguous_runs(&[3]), vec![(3, 3)]);
        assert_eq!(
            contiguous_runs(&[1, 2, 3, 5, 7, 8]),
            vec![(1, 3), (5, 5), (7, 8)]
        );
        assert_eq!(
            contiguous_runs(&[128, 129, 130, 5, 300, 301]),
            vec![(5, 5), (128, 130), (300, 301)]
        );
    }

    #[test]
    fn list_nums_formats_and_caps() {
        assert_eq!(list_nums(&[]), "");
        assert_eq!(list_nums(&[3, 8, 21]), "3、8、21");
        let many: Vec<u32> = (1..=30).collect();
        let s = list_nums(&many);
        assert!(s.contains("…等 30 个"), "{s}");
        assert_eq!(s.matches('、').count(), 20);
    }

    #[test]
    fn heuristic_segments_splits_by_markers() {
        let joined = "===== 第 1 页 =====\n试卷标题（前言应被丢弃）\n第1题 求极限\n内容甲\n2、求导数\n内容乙\n【3】 求积分\n内容丙\n===== 第 2 页 =====\n4． 求面积\n内容丁";
        let segs = heuristic_segments(joined);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].page, Some(1));
        assert!(segs[0].text.contains("求极限"));
        assert!(
            !segs[0].text.contains("试卷标题"),
            "前言应丢弃: {}",
            segs[0].text
        );
        assert!(segs[1].text.contains("求导数"));
        assert!(segs[2].text.contains("求积分"));
        assert_eq!(segs[3].page, Some(2));
        assert!(segs[3].text.contains("求面积"));
        assert_eq!(segs[3].no, 4);
    }

    #[test]
    fn heuristic_segments_no_markers_keeps_whole() {
        let segs = heuristic_segments("没有任何题号标记的正文\n第二行");
        assert_eq!(segs.len(), 1);
        assert!(segs[0].text.contains("没有任何题号标记"));
    }

    #[test]
    fn question_number_prefix_variants() {
        assert!(question_number_prefix_len("第12题 求解").is_some());
        assert!(question_number_prefix_len("第十二题 求解").is_some());
        assert!(question_number_prefix_len("3、求解").is_some());
        assert!(question_number_prefix_len("3. 求解").is_some());
        assert!(question_number_prefix_len("3．求解").is_some());
        assert!(question_number_prefix_len("【12】求解").is_some());
        assert!(question_number_prefix_len("[3] 求解").is_some());
        assert!(question_number_prefix_len("1234、太多位").is_none());
        assert!(question_number_prefix_len("题目3、不是行首数字").is_none());
        assert!(question_number_prefix_len("第题 缺编号").is_none());
    }

    #[test]
    fn strip_leading_score_variants() {
        assert_eq!(
            strip_leading_score("（20分） 讨论下列积分的收敛性"),
            "讨论下列积分的收敛性"
        );
        assert_eq!(strip_leading_score("(20分) 讨论"), "讨论");
        assert_eq!(strip_leading_score("（20 分） 讨论"), "讨论");
        assert_eq!(strip_leading_score("(10 points) Discuss"), "Discuss");
        assert_eq!(strip_leading_score("(10 Points) Discuss"), "Discuss");
        assert_eq!(strip_leading_score("20分 讨论"), "讨论");
        assert_eq!(strip_leading_score("7.5分 计算"), "计算");
        assert_eq!(strip_leading_score("【满分 20 分】证明"), "证明");
        assert_eq!(strip_leading_score("（本题20分）求解"), "求解");
        assert_eq!(strip_leading_score("**（20分）** 讨论"), "讨论");
        // 分数标注后残留的列表符号
        assert_eq!(strip_leading_score("（20分） * 讨论"), "讨论");
        assert_eq!(strip_leading_score("(15分)* 求解"), "求解");
        // 不误伤正文
        assert_eq!(strip_leading_score("讨论 20 分的分配"), "讨论 20 分的分配");
        assert_eq!(strip_leading_score("共轭复数 的性质"), "共轭复数 的性质");
        assert_eq!(strip_leading_score("(20) 求解"), "(20) 求解");
        assert_eq!(strip_leading_score("20 世纪数学"), "20 世纪数学");
        assert_eq!(strip_leading_score("3.5 小时"), "3.5 小时");
        assert_eq!(
            strip_leading_score("求 p>2 时级数的收敛性"),
            "求 p>2 时级数的收敛性"
        );
        // 与序号清洗串联：先剥序号再剥分数
        assert_eq!(
            strip_leading_score(strip_leading_number("3. （20分） 讨论")),
            "讨论"
        );
    }

    #[test]
    fn chunk_text_respects_boundaries() {
        let src = "a\n".repeat(1000); // 2000 字符
        let chunks = chunk_text(&src, 500);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.len() <= 500 + 10));
        let joined: String = chunks.concat();
        assert_eq!(joined, src);
    }

    #[test]
    fn chunk_text_single_small() {
        let chunks = chunk_text("hello\nworld\n", 10000);
        assert_eq!(chunks.len(), 1);
    }

    #[test]
    fn strip_leading_number_variants() {
        assert_eq!(
            strip_leading_number("3. 设函数 f(x)=..."),
            "设函数 f(x)=..."
        );
        assert_eq!(strip_leading_number("12、计算行列式"), "计算行列式");
        assert_eq!(strip_leading_number("（2）证明：..."), "证明：...");
        assert_eq!(strip_leading_number("(15) 求解"), "求解");
        assert_eq!(strip_leading_number("第5题：求解"), "求解");
        assert_eq!(strip_leading_number("第 123 题 求极限"), "求极限");
        assert_eq!(strip_leading_number("3) 讨论"), "讨论");
    }

    #[test]
    fn strip_leading_number_markdown_wrapped() {
        // Markdown 加粗/斜体包裹
        assert_eq!(
            strip_leading_number("**3.** 设函数 f(x)=..."),
            "设函数 f(x)=..."
        );
        assert_eq!(strip_leading_number("*12* 计算"), "计算");
        assert_eq!(strip_leading_number("**（2）** 证明：..."), "证明：...");
        // Markdown 标题
        assert_eq!(strip_leading_number("### 3. 求解"), "求解");
        // 题号独占一行
        assert_eq!(
            strip_leading_number("3.\n设函数 f(x)=..."),
            "设函数 f(x)=..."
        );
    }

    #[test]
    fn strip_leading_number_new_markers() {
        // 方括号题号
        assert_eq!(strip_leading_number("【2】证明：..."), "证明：...");
        assert_eq!(strip_leading_number("〔3〕求解"), "求解");
        assert_eq!(strip_leading_number("［15］讨论"), "讨论");
        // 冒号分隔
        assert_eq!(strip_leading_number("3：设函数"), "设函数");
        assert_eq!(strip_leading_number("12: 求解"), "求解");
        // 全角数字
        assert_eq!(strip_leading_number("３．求解"), "求解");
        assert_eq!(strip_leading_number("第３题：求极限"), "求极限");
    }

    #[test]
    fn strip_leading_number_extended_negative_cases() {
        // 小数与时间不能误剥
        assert_eq!(strip_leading_number("1.5 元"), "1.5 元");
        assert_eq!(strip_leading_number("12:30 到达"), "12:30 到达");
        // 正文数字开头但不是题号
        assert_eq!(strip_leading_number("1984年考研题"), "1984年考研题");
        assert_eq!(strip_leading_number("3x+5=0"), "3x+5=0");
        // 没有正文只剩题号时也不 panic
        assert_eq!(strip_leading_number("第5题"), "");
        assert_eq!(strip_leading_number("3."), "");
        assert_eq!(strip_leading_number("**3.**"), "");
    }

    #[test]
    fn coerce_segments_various_shapes() {
        use serde_json::json;
        // 顶层数组
        let arr = json!([{"no":1,"text":"题1"},{"no":2,"text":"题2"}]);
        assert_eq!(coerce_segments(&arr).unwrap().len(), 2);
        // 常见包壳键名（含递归一层）
        for key in [
            "questions",
            "segments",
            "items",
            "results",
            "result",
            "data",
            "题目",
        ] {
            let wrapped = json!({key: [{"no":1,"text":"题"}]});
            assert_eq!(coerce_segments(&wrapped).unwrap().len(), 1, "key={key}");
        }
        let double = json!({"result": {"questions": [{"no":1,"text":"题"}]}});
        assert_eq!(coerce_segments(&double).unwrap().len(), 1);
        // text 字段别名
        let aliased = json!([{"no":1,"content":"题干"}]);
        assert_eq!(coerce_segments(&aliased).unwrap()[0].text, "题干");
        // 缺 no 也能解析（默认 0）
        let no_num = json!([{"text":"题"}]);
        assert_eq!(coerce_segments(&no_num).unwrap()[0].no, 0);
        // 单题对象（漏了数组包裹）
        let single = json!({"no":1,"text":"题"});
        assert_eq!(coerce_segments(&single).unwrap().len(), 1);
        // 以序号为键的 map
        let keyed = json!({"1":{"no":1,"text":"a"},"2":{"no":2,"text":"b"}});
        assert_eq!(coerce_segments(&keyed).unwrap().len(), 2);
        // 认不出的形态 → None
        assert!(coerce_segments(&json!({"foo":"bar"})).is_none());
        assert!(coerce_segments(&json!("纯文本")).is_none());
    }

    #[test]
    fn unwrap_envelope_various_shapes() {
        use serde_json::json;
        let direct = json!({"body_markdown":"题","answer_markdown":"","qtype":"计算","knowledge":[],"keywords":[],"difficulty":3});
        assert_eq!(unwrap_envelope(&direct), direct);
        let wrapped = json!({"result": {"body_markdown":"题","answer_markdown":"","qtype":"计算","knowledge":[],"keywords":[],"difficulty":3}});
        assert_eq!(unwrap_envelope(&wrapped), *wrapped.get("result").unwrap());
        // result 不是对象时不剥
        let stray = json!({"result": 42, "body_markdown":"题","answer_markdown":"","qtype":"计算","knowledge":[],"keywords":[],"difficulty":3});
        assert_eq!(unwrap_envelope(&stray), stray);
    }

    #[test]
    fn parse_page_ranges_variants() {
        assert_eq!(parse_page_ranges("").unwrap(), None);
        assert_eq!(parse_page_ranges("  ").unwrap(), None);
        assert_eq!(parse_page_ranges("5").unwrap(), Some(vec![5]));
        assert_eq!(
            parse_page_ranges("128-131").unwrap(),
            Some(vec![128, 129, 130, 131])
        );
        assert_eq!(
            parse_page_ranges("128-130, 5, 300-301").unwrap(),
            Some(vec![5, 128, 129, 130, 300, 301])
        );
        // 重叠去重 + 排序
        assert_eq!(
            parse_page_ranges("10-12,11,9").unwrap(),
            Some(vec![9, 10, 11, 12])
        );
        assert!(parse_page_ranges("abc").is_err());
        assert!(parse_page_ranges("0").is_err());
        assert!(parse_page_ranges("12-5").is_err());
    }

    #[test]
    fn truncate_math_safe_cuts_unclosed_math() {
        assert_eq!(truncate_math_safe("前$$abcdefghij$$后", 8), "前");
        assert_eq!(truncate_math_safe("前$x^2$后", 4), "前");
        assert_eq!(truncate_math_safe("前\\[x^2\\]后", 5), "前");
        assert_eq!(truncate_math_safe("前$$x^2$$后", 20), "前$$x^2$$后");
    }

    #[test]
    fn normalize_chapter_variants() {
        assert_eq!(
            normalize_chapter("多元函数微分学/偏导数"),
            "多元函数微分学/偏导数"
        );
        assert_eq!(
            normalize_chapter("多元函数微分学 / 偏导数"),
            "多元函数微分学/偏导数"
        );
        assert_eq!(
            normalize_chapter("多元函数微分学／偏导数"),
            "多元函数微分学/偏导数"
        );
        assert_eq!(normalize_chapter("  多元函数微分学  "), "多元函数微分学");
        assert_eq!(normalize_chapter("a//b"), "a/b");
    }

    #[test]
    fn strip_leading_number_negative_cases() {
        // 正文小问 / 小数 / 普通开头不动
        assert_eq!(strip_leading_number("1.5 是方程的根"), "1.5 是方程的根");
        assert_eq!(strip_leading_number("2024 年考研题"), "2024 年考研题");
        assert_eq!(
            strip_leading_number("设 f(x) 在 x=1 处连续"),
            "设 f(x) 在 x=1 处连续"
        );
        // 只剥离开头一个序号
        assert_eq!(strip_leading_number("(1) (2) 两问"), "(2) 两问");
    }

    #[test]
    fn constrain_chapter_to_whitelist() {
        let toc = [
            "多元函数微分学".to_string(),
            "多元函数微分学/偏导数".to_string(),
            "重积分/三重积分".to_string(),
        ];
        // 无白名单：原样通过（清理首尾杂质）
        assert_eq!(
            constrain_chapter(Some(" 偏导数 ".into()), None).as_deref(),
            Some("偏导数")
        );
        // 精确匹配
        assert_eq!(
            constrain_chapter(Some("重积分/三重积分".into()), Some(&toc)).as_deref(),
            Some("重积分/三重积分")
        );
        // 只写末级主题名 → 补全路径
        assert_eq!(
            constrain_chapter(Some("偏导数".into()), Some(&toc)).as_deref(),
            Some("多元函数微分学/偏导数")
        );
        // 带杂质（书名号/前导序号点）→ 包含匹配
        assert_eq!(
            constrain_chapter(Some("《重积分/三重积分》".into()), Some(&toc)).as_deref(),
            Some("重积分/三重积分")
        );
        // 不认识的章节 → None（归未分类，由用户拖拽归类）
        assert_eq!(constrain_chapter(Some("高等代数".into()), Some(&toc)), None);
        assert_eq!(constrain_chapter(Some("".into()), Some(&toc)), None);
        assert_eq!(constrain_chapter(None, Some(&toc)), None);
        // 白名单为空 = 不约束
        assert_eq!(
            constrain_chapter(Some("任意章".into()), Some(&[])).as_deref(),
            Some("任意章")
        );
    }

    #[test]
    fn strip_page_headers_removes_markers() {
        let t = "===== 第 1 页 =====\n第一行\n===== 第 2 页 =====\n第二行";
        assert_eq!(strip_page_headers(t), "第一行\n第二行");
    }

    #[test]
    fn looks_compressed_catches_summary_and_placeholder() {
        // 长转写被概括成一句话
        let long_seg = format!(
            "3. 求极限\n{}",
            "已知函数 f(x) 在 x=0 处连续且可导，讨论其性质。".repeat(20)
        );
        assert!(looks_compressed(&long_seg, "求极限（略）", ""));
        // 模型自编的占位话术
        assert!(looks_compressed(
            "3. 证明两个极限等式 (1)...(2)...",
            "证明两个极限等式（含 (1)(2)）（原题小问待补充）",
            ""
        ));
        // 完整正文不误伤
        assert!(!looks_compressed(&long_seg, &long_seg, ""));
        // 短题不检查
        assert!(!looks_compressed("3. 求 1+1", "求 1+1", ""));
        // 转写含长答案、正文只有题干：保留 1/4 以上即不报警
        let with_answer = format!("{}解答：{}", "题目内容".repeat(30), "解析".repeat(60));
        let stem_only = "题目内容".repeat(30);
        assert!(!looks_compressed(&with_answer, &stem_only, ""));
        // 长证明题：题干远短于转写 1/4，但证明完整放在 answer_markdown → 不报警
        let proof_seg = format!("{}证明：{}", "题目内容".repeat(10), "证明步骤".repeat(80));
        let stem = "题目内容".repeat(10);
        let answer = "证明步骤".repeat(80);
        assert!(!looks_compressed(&proof_seg, &stem, &answer));
        // 题干与答案合计仍严重缩水 → 报警
        assert!(looks_compressed(&proof_seg, &stem, "证毕"));
    }

    #[test]
    fn example_detection_skips_numbered_examples_only() {
        // 各种例题题号形态
        assert!(looks_like_example("例 3.1 设 f(x)=..."));
        assert!(looks_like_example("例2、计算二重积分"));
        assert!(looks_like_example("例3：证明隐函数求导公式"));
        assert!(looks_like_example("  例 16.5 求偏导"));
        // 正文用语不误伤
        assert!(!looks_like_example("例如，当 x→0 时 sin x ~ x"));
        assert!(!looks_like_example("例3个连续函数的和仍连续"));
        assert!(!looks_like_example("3. 求极限（参看例 2.1 的方法）"));
        assert!(!looks_like_example("习题 1. 计算下列极限"));
    }

    #[test]
    fn segment_chunks_split_by_page_count() {
        // 20 页短转写 → 每块 ≤ SEG_CHUNK_PAGES 页
        let texts: Vec<String> = (1..=20).map(|i| format!("第{i}页内容")).collect();
        let nos: Vec<u32> = (1..=20).collect();
        let chunks = build_segment_chunks(&texts, &nos);
        assert_eq!(chunks.len(), 3); // 8 + 8 + 4
        assert!(chunks
            .iter()
            .all(|c| c.matches("===== 第").count() <= SEG_CHUNK_PAGES));
        // 页标头与页码正确，块间不重叠不遗漏
        let joined = chunks.join("\n\n");
        for i in 1..=20 {
            assert!(
                joined.contains(&format!("===== 第 {i} 页 =====")),
                "缺第 {i} 页"
            );
        }
        assert_eq!(joined.matches("第1页内容").count(), 1);
        assert_eq!(joined.matches("第20页内容").count(), 1);
    }

    #[test]
    fn segment_chunks_split_by_chars() {
        // 单页就超长：字符上限应把它单独成块，而不是与后页粘在一起
        let long = "字".repeat(SEG_CHUNK_CHARS);
        let texts = vec![long.clone(), "短".into()];
        let nos = vec![1, 2];
        let chunks = build_segment_chunks(&texts, &nos);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].matches("===== 第").count(), 1);
        assert!(chunks[0].len() > SEG_CHUNK_CHARS);
    }

    #[test]
    fn split_pages_at_half_splits_on_headers() {
        let mut joined = String::new();
        for i in 1..=4 {
            joined.push_str(&format!("===== 第 {i} 页 =====\n第{i}页内容\n"));
        }
        let (a, b) = split_pages_at_half(&joined).expect("应能对半分");
        assert!(a.contains("第1页内容") && a.contains("第2页内容"));
        assert!(!a.contains("第3页内容"));
        assert!(b.contains("===== 第 3 页 ====="), "后半应保留页标头: {b}");
        assert!(b.contains("第4页内容"));
        // 不足 2 页无法对半分
        assert!(split_pages_at_half("===== 第 1 页 =====\n只有一页").is_none());
    }

    #[test]
    fn figure_crop_rect_scales_and_validates() {
        // 正常框：按比例换算像素（1000×2000 页，右下半区）
        assert_eq!(
            figure_crop_rect([0.5, 0.5, 1.0, 1.0], 1000, 2000),
            Some((500, 1000, 500, 1000))
        );
        // 坐标轻微越界收拢、顺序颠倒自动纠正
        assert_eq!(
            figure_crop_rect([1.02, 1.01, 0.5, 0.5], 1000, 2000),
            Some((500, 1000, 500, 1000))
        );
        // 面积过小（<0.5%）视为误检
        assert!(figure_crop_rect([0.0, 0.0, 0.02, 0.02], 1000, 2000).is_none());
        // 非法值拒绝
        assert!(figure_crop_rect([f64::NAN, 0.0, 1.0, 1.0], 1000, 2000).is_none());
        assert!(figure_crop_rect([0.0, 0.0, 1.0, 1.0], 0, 2000).is_none());
        // 整页框合法（等价于退回整页，无害）
        assert_eq!(
            figure_crop_rect([0.0, 0.0, 1.0, 1.0], 1000, 2000),
            Some((0, 0, 1000, 2000))
        );
        // 像素裁剪不越界：贴边框（面积达标）收拢后不越界
        let (x, y, w, h) = figure_crop_rect([0.9, 0.9, 1.0, 1.0], 1000, 2000).unwrap();
        assert!(x + w <= 1000 && y + h <= 2000 && w >= 1 && h >= 1);
    }

    // ---- v0.41.1 查重 LLM 终审（LLM-as-a-judge）----

    #[test]
    fn judge_verdict_parsing() {
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        // 高置信 same/different 才足以推翻阈值判定
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"same","confidence":0.95}"#)),
            JudgeVerdict::Same
        );
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"DIFFERENT","confidence":0.9}"#)),
            JudgeVerdict::Different
        );
        // 大小写容忍
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"Same","confidence":0.85}"#)),
            JudgeVerdict::Same
        );
        // variant 一律留人工；低置信 same/different 也不自动处置
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"variant","confidence":0.99}"#)),
            JudgeVerdict::Unknown
        );
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"same","confidence":0.6}"#)),
            JudgeVerdict::Unknown
        );
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"different","confidence":0.5}"#)),
            JudgeVerdict::Unknown
        );
        // 缺字段/未知值/非 JSON 结构 → Unknown（保守回落，不 panic）
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"same"}"#)),
            JudgeVerdict::Unknown
        );
        assert_eq!(
            parse_judge_verdict(&j(r#"{"relation":"foo","confidence":1}"#)),
            JudgeVerdict::Unknown
        );
        assert_eq!(parse_judge_verdict(&j(r#"{}"#)), JudgeVerdict::Unknown);
    }

    #[test]
    fn strip_answer_section_cuts_and_truncates() {
        let body = "求极限 $x\\to 0$\n## 答案\n答案是 1\n后续解析……";
        let stem = strip_answer_section(body);
        assert!(stem.contains("求极限"));
        assert!(!stem.contains("答案是"), "答案节应被截掉: {stem}");
        // 无答案节时原样（截断上限内）
        assert_eq!(strip_answer_section("只有题干"), "只有题干");
        // 超长题干截到 1500 字符以内
        let long = "长".repeat(5000);
        assert!(strip_answer_section(&long).chars().count() <= 1500);
    }
}
