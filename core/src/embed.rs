//! 相似题引擎：embedding 计算（OpenAI 兼容 /embeddings）+ 本地余弦检索。
//! 10K 量级在内存里做余弦相似度完全够用（10K × 1.5K 维 × 4B ≈ 60MB），
//! 无需引入向量数据库。
//! 双通道（v0.41.0）：embedding 输入是 clean_embed_text（规范化 LaTeX，语义保留）；
//! LCS 文本通道是 clean_sig_text（单字符骨架签名，只管"近逐字"检测）。
//! 两路文本都随向量存进 embeddings 表（etext / sig），hybrid_score 里严禁交叉使用。

use crate::db::IndexDb;
use crate::llm::LlmClient;
use crate::model::{LlmConfig, SimilarHit, SimilarityRelation};
use anyhow::Result;

pub const CLEAN_VERSION: u32 = 4;

/// embedding 输入文本（v0.41.0 重写）：只保留题干（同 clean_sig_text 的截断规则），
/// 公式不再剥成单字符签名，而是**归一化后的 LaTeX 原文**——v0.26.x 的字符签名
/// 丢掉了公式全部语义，embedding 模型只能看到零碎字母。归一化折叠排版差异：
/// 同一公式的不同写法（\dfrac vs \frac、\left(\right)、\mathrm{d}x vs dx、空白）
/// 产生同一字符串，避免"写法不同=向量不同"。
/// 正文空白折叠为单空格；公式内空白全部删除（数学模式本就不计空白）。
pub fn clean_embed_text(body: &str) -> String {
    // 题干：优先按 "## 答案" 系列切，否则按任何二级标题截断
    let stem = match crate::export::split_answer(body) {
        (s, a) if !a.is_empty() || s != body.trim() => s,
        _ => {
            let cut = body.find("\n## ").map(|p| &body[..p]);
            cut.unwrap_or(body).trim().to_string()
        }
    };
    let mut out = String::with_capacity(stem.len());
    let mut chars = stem.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // \(...\) / \[...\] → $...$ / $$...$$
            '\\' if matches!(chars.peek(), Some(&'(') | Some(&'[')) => {
                let display = chars.peek() == Some(&'[');
                chars.next(); // consume ( or [
                let raw = take_formula(&mut chars, FormulaClose::Paren, display);
                push_formula(&mut out, &raw, display);
            }
            '$' => {
                let double = chars.peek() == Some(&'$');
                if double {
                    chars.next();
                }
                let raw = take_formula(&mut chars, FormulaClose::Dollar, double);
                push_formula(&mut out, &raw, double);
            }
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.chars().take(2000).collect()
}

/// 公式结束定界符：Paren = \前的 ( 或 [ 后的 ) / ]；Dollar = 任意 $（与原清洗一致不认 \$ 转义）。
enum FormulaClose {
    Paren,
    Dollar,
}

/// 从 chars 中取出公式原始内容直到结束定界符。display（$$/\[）允许跨行且收尾吞掉第二个 $，
/// 单 $ 遇换行即停（与原清洗规则一致）。
fn take_formula(
    chars: &mut std::iter::Peekable<std::str::Chars>,
    close: FormulaClose,
    display: bool,
) -> String {
    let mut raw = String::new();
    let mut prev_backslash = false;
    for c2 in chars.by_ref() {
        let hit = match close {
            FormulaClose::Paren => prev_backslash && (c2 == ')' || c2 == ']'),
            FormulaClose::Dollar => c2 == '$',
        };
        if hit {
            if matches!(close, FormulaClose::Dollar) && display && chars.peek() == Some(&'$') {
                chars.next(); // 吞掉 $$ 的第二个 $
            }
            break;
        }
        if c2 == '\n' && !display {
            break;
        }
        prev_backslash = c2 == '\\';
        raw.push(c2);
    }
    raw
}

/// 把归一化后的公式追加到输出（带 $ 定界符）。内容为空时忽略，避免吃掉正文。
fn push_formula(out: &mut String, raw: &str, display: bool) {
    let norm = normalize_tex(raw);
    if norm.is_empty() {
        return;
    }
    out.push('$');
    if display {
        out.push('$');
    }
    out.push_str(&norm);
    out.push('$');
    if display {
        out.push('$');
    }
}

/// LaTeX 归一化：同一公式的不同写法折叠成同一字符串。
/// 1. 空白（空格/制表/换行）全部删除——数学模式不计空白；
/// 2. 别名统一：\dfrac \tfrac \cfrac → \frac；
/// 3. 纯排版命令删除：\left \right \big 系 \displaystyle \limits \nolimits
///    与空白命令 \! \, \; \: \  ~ \quad \qquad \hspace；
/// 4. \mathrm \mathit \mathbf \mathsf \mathcal \boldsymbol \operatorname \text 等
///    字体/名称包装直接 unwrap 为内容（\mathrm{d}x → dx）。
/// 其余命令原样保留（\sqrt \sin \sum …），保证语义不丢。
fn normalize_tex(raw: &str) -> String {
    const ALIAS: &[(&str, &str)] = &[("dfrac", "frac"), ("tfrac", "frac"), ("cfrac", "frac")];
    const DROP: &[&str] = &[
        "left",
        "right",
        "big",
        "Big",
        "bigg",
        "Bigg",
        "bigl",
        "bigr",
        "Bigl",
        "Bigr",
        "displaystyle",
        "limits",
        "nolimits",
        "quad",
        "qquad",
        "hspace",
        "hfill",
        "mspace",
    ];
    const UNWRAP: &[&str] = &[
        "mathrm",
        "mathit",
        "mathbf",
        "mathsf",
        "mathcal",
        "mathscr",
        "boldsymbol",
        "operatorname",
        "text",
        "textbf",
        "textit",
        "mathop",
        "mathbin",
        "mathrel",
        "mathinner",
    ];
    let mut out = String::with_capacity(raw.len());
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        // 读命令名（字母序列；非字母命令如 \, \! \{ 单独处理）
        let mut name = String::new();
        while let Some(&c2) = it.peek() {
            if c2.is_ascii_alphabetic() {
                name.push(c2);
                it.next();
            } else if c2 == ' ' {
                it.next(); // "\ " 空白命令：吞掉空格
                break;
            } else {
                break;
            }
        }
        if name.is_empty() {
            // 单字符命令：空白类丢弃，\{ \} \$ 等保留
            if let Some(&c2) = it.peek() {
                if ",;:!~".contains(c2) {
                    it.next();
                } else {
                    out.push('\\');
                    out.push(c2);
                    it.next();
                }
            }
            continue;
        }
        if let Some((_, to)) = ALIAS.iter().find(|(a, _)| *a == name) {
            out.push('\\');
            out.push_str(to);
        } else if UNWRAP.contains(&name.as_str()) {
            // unwrap：字体/名称包装的内容直接复制，命令名与包裹 {} 都不回写
            // （\mathrm{d}x → dx，而不是留下 {d}x）
            if it.peek() == Some(&'{') {
                it.next(); // 吞参数开始 {
                let mut depth = 1;
                for c2 in it.by_ref() {
                    match c2 {
                        '{' => {
                            depth += 1;
                            out.push('{');
                        }
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            out.push('}');
                        }
                        c2 if c2.is_whitespace() => {}
                        c2 => out.push(c2),
                    }
                }
            }
        } else if DROP.contains(&name.as_str()) {
            // 整命令丢弃
        } else {
            out.push('\\');
            out.push_str(&name);
        }
    }
    collapse_single_char_braces(&out)
}

/// `^{x}` / `_{x}`（单字符参数）去花括号：`\sin ^{3}(x)` 与 `\sin^3(x)` 归一成同一串。
fn collapse_single_char_braces(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if (chars[i] == '^' || chars[i] == '_')
            && i + 3 < chars.len()
            && chars[i + 1] == '{'
            && chars[i + 3] == '}'
        {
            out.push(chars[i]);
            out.push(chars[i + 2]);
            i += 4;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// LCS 文本通道输入（v0.26.7 清洗规则，v0.41.0 由 clean_embed_text 更名独立）：
/// 1. 只保留题干——按 "## 答案" 切掉答案，遇 "## 解析"/"## 分析"/"## 点评" 等小节标题也截断，
///    避免答案/解析的有无和详略把相同题干的向量拉偏；
/// 2. 公式（`$...$` / `$$...$$` / `\(...\)` / `\[...\]`）提取签名：丢掉 LaTeX 命令名，
///    **保留结构符 `= + - ( ) ^ _` 和字母/数字**——v0.26.6 把结构符也丢了，
///    `xy''+y'-y=0` 和 `y^{(4)}=y` 只剩骨架字母几乎重合导致 LCS 虚高 100%；
///    保留结构后两式签名 `xy+y-y=0` vs `y4=y` 明显不同。命令写法差异仍被抹平。
/// 3. 截断前 2000 字符（与之前一致）。
pub fn clean_sig_text(body: &str) -> String {
    // 1. 题干：优先按 "## 答案" 系列切，否则按任何二级标题截断
    let stem = match crate::export::split_answer(body) {
        (s, a) if !a.is_empty() || s != body.trim() => s,
        _ => {
            let cut = body.find("\n## ").map(|p| &body[..p]);
            cut.unwrap_or(body).trim().to_string()
        }
    };
    // 2. 公式 → 变量/数字签名
    let mut out = String::with_capacity(stem.len());
    let mut chars = stem.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some(&'(') | Some(&'[')) => {
                chars.next(); // consume ( or [
                let mut sig = String::new();
                let mut prev_backslash = false;
                for c2 in chars.by_ref() {
                    if prev_backslash && (c2 == ')' || c2 == ']') {
                        break;
                    }
                    push_sig_char(&mut sig, c2, &mut prev_backslash);
                }
                out.push_str(&formula_sig(&sig));
            }
            '$' => {
                let double = chars.peek() == Some(&'$');
                if double {
                    chars.next();
                }
                let mut sig = String::new();
                let mut prev_backslash = false;
                let mut closed = false;
                for c2 in chars.by_ref() {
                    if double {
                        if c2 == '$' {
                            // $$ 结束：吞掉第二个 $
                            if chars.peek() == Some(&'$') {
                                chars.next();
                            }
                            closed = true;
                            break;
                        }
                    } else if c2 == '$' {
                        closed = true;
                        break;
                    }
                    if c2 == '\n' && !double {
                        break;
                    }
                    push_sig_char(&mut sig, c2, &mut prev_backslash);
                }
                // 未闭合的 $ 当作普通字符输出，避免吃掉正文
                if closed || !sig.is_empty() {
                    out.push_str(&formula_sig(&sig));
                }
            }
            c => out.push(c),
        }
    }
    out.chars().take(2000).collect()
}

/// 把公式内部字符折进签名缓冲（v0.26.7）：字母/数字/结构符 `= + - ( ) ^ _` 保留，
/// 其余（空格、逗号、`{}` 等）丢弃；backslash 引入的命令名整体丢弃。
/// 结构符保留让公式骨架参与比较：xy+y-y=0 与 y4=y 明显不同（v0.26.6 骨架丢失会撞车）。
fn push_sig_char(sig: &mut String, c: char, in_command: &mut bool) {
    if *in_command {
        // v0.27.3 连续 LaTeX 命令（\int\frac、\infty\frac）：反斜杠表示新命令开始，
        // 仍处于命令模式。旧逻辑把它当"命令结束符"吞掉，第二个命令名（frac）随即
        // 被当成普通字母漏进签名——所有多命令公式共享 frac/sqrt/sin 碎片，
        // 文本相似度虚高（配合 LCS 短文本问题曾给无关题 94.1%）。
        if c == '\\' {
            return;
        }
        if c.is_ascii_alphabetic() {
            return; // 命令名继续
        }
        *in_command = false;
        keep(sig, c);
        return;
    }
    if c == '\\' {
        *in_command = true;
        return;
    }
    keep(sig, c);
}

fn keep(sig: &mut String, c: char) {
    if c.is_alphanumeric() || matches!(c, '.' | '\'' | '=' | '+' | '-' | '(' | ')' | '^' | '_') {
        if !sig.is_empty() && !sig.ends_with(' ') {
            sig.push(' ');
        }
        sig.push(c);
    }
}

/// 签名收尾：内容为空 → 统一「[公式]」，否则包一层「[...]」便于和正文区分。
fn formula_sig(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        "[公式]".to_string()
    } else {
        format!("[{t}]")
    }
}

/// 为所有缺少 embedding 的题目补算。返回新增数量。
/// 双文本（v0.41.0）：embedding 输入是 clean_embed_text（规范化 LaTeX），
/// LCS 通道输入是 clean_sig_text（字符骨架签名），两者一起存进 embeddings 表。
pub fn embed_missing(
    db: &IndexDb,
    cfg: &LlmConfig,
    mut on_progress: impl FnMut(u32, u32) + Send,
) -> Result<u32> {
    let missing = db.missing_embeddings(cfg)?;
    let total = missing.len() as u32;
    if missing.is_empty() {
        return Ok(0);
    }
    let client = LlmClient::new(cfg.clone())?;
    let model = cfg
        .embedding_model
        .clone()
        .unwrap_or_else(|| "text-embedding-3-small".into());
    let config_key = crate::db::embedding_config_key(cfg);
    let done = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let workers = missing.len().div_ceil(32).min(4);
    let connections: Vec<IndexDb> = (0..workers)
        .map(|_| db.clone_connection())
        .collect::<Result<_>>()?;
    let missing = std::sync::Arc::new(missing);
    let model = std::sync::Arc::new(model);
    let config_key = std::sync::Arc::new(config_key);
    let on_progress = std::sync::Mutex::new(&mut on_progress);
    let outcome = std::thread::scope(|scope| -> Result<()> {
        let mut results = Vec::new();
        let mut first_error = None;
        for db in connections {
            let client = client.clone();
            let missing = missing.clone();
            let model = model.clone();
            let config_key = config_key.clone();
            let done = done.clone();
            let completed = completed.clone();
            let on_progress = &on_progress;
            results.push(scope.spawn(move || -> Result<()> {
                loop {
                    let start = done.fetch_add(32, std::sync::atomic::Ordering::SeqCst) as usize;
                    if start >= missing.len() {
                        break;
                    }
                    let end = (start + 32).min(missing.len());
                    let chunk = &missing[start..end];
                    let mut texts = Vec::with_capacity(chunk.len());
                    for id in chunk {
                        let rec = db
                            .get_question(id)?
                            .ok_or_else(|| anyhow::anyhow!("题目已删除: {id}"))?;
                        texts.push((
                            clean_embed_text(&rec.doc.body),
                            clean_sig_text(&rec.doc.body),
                            crate::db::embedding_content_hash(&rec.doc.body),
                        ));
                    }
                    let etexts: Vec<String> = texts.iter().map(|(e, _, _)| e.clone()).collect();
                    let vectors = embed_with_retry(&client, &etexts)?;
                    if vectors.len() != texts.len()
                        || vectors
                            .iter()
                            .any(|v| v.is_empty() || v.iter().any(|x| !x.is_finite()))
                    {
                        anyhow::bail!("embedding 返回数量或维度异常");
                    }
                    if vectors.iter().any(|v| v.len() != vectors[0].len()) {
                        anyhow::bail!("embedding 返回维度不一致");
                    }
                    for ((id, (etext, sig, hash)), vector) in chunk.iter().zip(&texts).zip(vectors)
                    {
                        db.set_embedding(
                            id,
                            &vector,
                            &model,
                            sig,
                            etext,
                            hash,
                            CLEAN_VERSION,
                            &config_key,
                        )?;
                    }
                    let completed = completed
                        .fetch_add(chunk.len() as u32, std::sync::atomic::Ordering::SeqCst)
                        + chunk.len() as u32;
                    if let Ok(mut callback) = on_progress.lock() {
                        callback(completed.min(total), total);
                    }
                }
                Ok(())
            }));
        }
        for handle in results {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
                Err(_) => {
                    if first_error.is_none() {
                        first_error = Some(anyhow::anyhow!("embedding 工作线程异常"));
                    }
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    });
    outcome?;
    Ok(total)
}

fn embed_with_retry(client: &LlmClient, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let mut last = None;
    for attempt in 0..3 {
        match client.embed(texts) {
            Ok(v) => return Ok(v),
            Err(e) => {
                last = Some(e);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(400 << attempt));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("embedding 调用失败")))
}

/// 混合相似度（v0.26.6，v0.27.3 修订）：embedding 余弦 与 LCS 覆盖率 取较大者。
/// 纯 embedding 对"措辞几乎相同、个别字不同"的中文题干会压到 0.8x（用户实测：
/// "证明极限惟一性、局部有界性…" vs "叙述…极限唯一性、局部有界性…" 只有 0.84），
/// 而 LCS 覆盖率（最长公共子序列 / 较短文本长）对这类近逐字文本能到 0.88+，
/// 与"几乎完全一样"的直觉一致；对真正改写的题 embedding 仍主导。
/// 文本度量只在 cos ≥ 0.45 时才算（近逐字文本的 cos 必然 ≥0.8，真正无关的题
/// cos 远低于此，可直接跳过 O(nm) 的 DP）。
pub fn hybrid_score(cos: f32, a: &str, b: &str) -> f32 {
    if cos < 0.45 {
        return cos;
    }
    // v0.26.7 题量惩罚：题干里小问/小题数量不同（(1)(2)(3) vs 只有 (2)），
    // 即便共享的小问逐字相同也不是"重复题"。惩罚同时作用于文本分与 embedding 分：
    // 题量不一致时 embedding 再高也只能封顶 0.75（标"可能相关"由人工确认，
    // 但绝不会到 0.98 自动去重线，也不该显示成 100% 的样子）。
    let penalty = question_count_penalty(a, b);
    let text = discounted_text_score(a, b);
    if penalty < 1.0 {
        return (cos.min(0.75) * penalty).max(text * penalty);
    }
    let base = cos.max(text);
    intent_adjusted_score(base, a, b)
}

const INTENT_TERMS: &[&str] = &[
    "单调区间",
    "单调性",
    "极值",
    "最值",
    "拐点",
    "凹凸性",
    "极限",
    "连续",
    "一致连续",
    "导数",
    "微分",
    "积分",
    "重积分",
    "曲线积分",
    "曲面积分",
    "级数",
    "收敛",
    "发散",
    "有界",
    "无界",
    "上界",
    "下界",
    "保序",
    "夹逼",
    "唯一性",
    "零点",
    "反函数",
    "通项",
    "部分和",
    "泰勒",
    "傅里叶",
    "特征值",
    "特征向量",
    "秩",
    "逆矩阵",
    "行列式",
    "概率",
    "期望",
    "方差",
    "斜率",
    "切线",
    "法线",
    "面积",
    "体积",
    "最值",
];

fn text_intents(text: &str) -> Vec<&'static str> {
    let mut terms: Vec<&'static str> = INTENT_TERMS
        .iter()
        .copied()
        .filter(|t| text.contains(t))
        .collect();
    terms.sort_by_key(|t| std::cmp::Reverse(t.len()));
    let mut out: Vec<&'static str> = Vec::new();
    for term in terms {
        if !out.iter().any(|selected| term.contains(selected)) {
            out.push(term);
        }
    }
    out
}

fn intent_adjusted_score(base: f32, a: &str, b: &str) -> f32 {
    let ai = text_intents(a);
    let bi = text_intents(b);
    let disjoint = !ai.is_empty() && !bi.is_empty() && !ai.iter().any(|t| bi.contains(t));
    let proof_a = a.contains("证明") || a.contains("验证") || a.contains("叙述");
    let proof_b = b.contains("证明") || b.contains("验证") || b.contains("叙述");
    let compute_a = a.contains("计算") || a.contains("求解") || a.contains("求");
    let compute_b = b.contains("计算") || b.contains("求解") || b.contains("求");
    let mode_conflict = (proof_a && compute_b && !proof_b) || (proof_b && compute_a && !proof_a);
    if disjoint || mode_conflict {
        base.min(0.72)
    } else {
        base
    }
}

/// v0.27.3 长度失衡折扣后的文本分（v0.41.0 修订计量方式）。LCS containment 的分母
/// 是"较短文本"，极短题干（单个小公式）几乎必然是任何长公式的子序列：
/// v0.27.3 实测 ∫xdx/(4+x²)（签名 17 字符）在长证明题签名里按序全中 → 94.1%。
/// v0.41.0 用户又实测 \lim_{x→0}(cos x)^{1/x^2}：签名只有 11 个内容字符，
/// 但 keep() 逐字符插空格、formula_sig 加 [] 包裹，量出 24 字符——恰好越过
/// v0.27.3 "lo < 24" 的门槛，折扣被跳过，LCS 命中 22/24 = 91.7% 直接显示。
/// 因此长度一律按**内容字符**（去掉空格填充与括号包裹）计量：
/// 内容 < 24 字符且两题内容长度比 < 0.5 时按长度比线性折扣，交还 embedding 主导；
/// 近逐字题干（v0.26.6 目标案例）长度相近，不受影响。
fn discounted_text_score(a: &str, b: &str) -> f32 {
    let n = content_len(a);
    let m = content_len(b);
    let (lo, hi) = (n.min(m), n.max(m));
    if lo < 12 || hi == 0 {
        return 0.0; // 短到只剩骨架的文本不参与"近逐字"判定，交给 embedding
    }
    let lcs = lcs_containment(a, b);
    let lr = lo as f32 / hi as f32;
    if lo < 24 && lr < 0.5 {
        lcs * (lr / 0.5)
    } else {
        lcs
    }
}

/// 内容字符数：前 240 字符里非空白的字符（签名里的空格是 keep() 的填充，不计内容）。
fn content_len(s: &str) -> usize {
    const CAP: usize = 240;
    s.chars().take(CAP).filter(|c| !c.is_whitespace()).count()
}

/// 按小问数量差异惩罚：统计 `[公式]` 签名块数 + `(N)`/`（N）` 行首枚举标记，
/// 取两者较大者作为"题量"。一题为 0 时不惩罚（无小问结构的普通单题）。
fn question_count_penalty(a: &str, b: &str) -> f32 {
    let ca = question_count(a);
    let cb = question_count(b);
    if ca == 0 || cb == 0 {
        return 1.0;
    }
    if ca == cb {
        return 1.0;
    }
    let (lo, hi) = (ca.min(cb), ca.max(cb));
    if lo * 2 >= hi {
        // 差一个小问/覆盖过半：(1)(2) vs (2)(3)——封顶 0.75
        0.75
    } else {
        // 题量明显不同：封顶 0.6
        0.6
    }
}

/// 题干的小问数量估计：`(N)`/`（N）` 枚举标记 与 `[...]` 签名块数 之和。
/// 用户实测案例：`(1)…; (2)…` 两小题只有 2 个枚举标记，每个小题恰好 1 个公式块——
/// 取 max 会把 4 块公式只算 4、漏掉 (1)(2) 标记，得出 4 vs 4 的假"题量一致"。
/// 公式块≈小问数、枚举标记≈小问数，相加即"实际小问数的上界"，重复计数无害
/// （两题一致时惩罚因子也是 1.0，不影响）。
fn question_count(sig: &str) -> usize {
    let blocks = sig.matches('[').count();
    let mut marks = 0usize;
    let chars: Vec<char> = sig.chars().collect();
    let mut i = 0;
    while i + 2 < chars.len() {
        let is_paren = (chars[i] == '(' || chars[i] == '（')
            && chars[i + 2] == if chars[i] == '(' { ')' } else { '）' };
        if is_paren && chars[i + 1].is_numeric() {
            marks += 1;
            i += 3;
        } else {
            i += 1;
        }
    }
    if marks > 0 {
        marks
    } else if blocks > 0 {
        1
    } else {
        0
    }
}

/// 最长公共子序列长度 ÷ 较短文本长度。输入各截前 240 字符（开头承载主要差异），
/// O(nm) DP；由 hybrid_score 的 cos 门槛保证只在疑似相近时调用。
pub fn lcs_containment(a: &str, b: &str) -> f32 {
    const CAP: usize = 240;
    let va: Vec<char> = a.chars().take(CAP).collect();
    let vb: Vec<char> = b.chars().take(CAP).collect();
    let (n, m) = (va.len(), vb.len());
    if n == 0 || m == 0 {
        return 0.0;
    }
    let mut dp = vec![0u16; m + 1];
    for i in 1..=n {
        let mut prev = 0u16;
        for j in 1..=m {
            let tmp = dp[j];
            if va[i - 1] == vb[j - 1] {
                dp[j] = prev + 1;
            } else if dp[j - 1] > dp[j] {
                dp[j] = dp[j - 1];
            }
            prev = tmp;
        }
    }
    dp[m] as f32 / n.min(m) as f32
}

/// 待入库文本与题库的最佳匹配。
#[derive(Debug, Clone)]
pub struct DraftMatch {
    pub score: f32,
    pub match_id: String,
}

/// 批量为（尚未入库的）文本计算与题库中所有题目的最佳相似度。
/// texts 每项是 (embedding 输入, LCS 签名) 双文本（v0.41.0），与 embed_missing 同规则；
/// 题库为空时全部为 None。进度按「段」回调。
pub fn draft_best_matches(
    db: &IndexDb,
    cfg: &LlmConfig,
    texts: &[(String, String)],
    on_progress: impl Fn(u32, u32),
) -> Result<Vec<Option<DraftMatch>>> {
    let index = crate::similarity::SimilarityIndex::build(db, cfg)?;
    let mut out: Vec<Option<DraftMatch>> = Vec::with_capacity(texts.len());
    if index.is_empty() || texts.is_empty() {
        out.resize(texts.len(), None);
        return Ok(out);
    }
    let client = LlmClient::new(cfg.clone())?;
    let total = texts.len() as u32;
    let mut done = 0u32;
    for chunk in texts.chunks(32) {
        let etexts: Vec<String> = chunk.iter().map(|(e, _)| e.clone()).collect();
        let vectors = embed_with_retry(&client, &etexts)?;
        for (v, (_, qsig)) in vectors.iter().zip(chunk.iter()) {
            let best = index
                .search(v, qsig, 1, None)
                .into_iter()
                .next()
                .map(|(i, score)| DraftMatch {
                    score,
                    match_id: index.entry(i).0.to_string(),
                });
            out.push(best);
            done += 1;
            on_progress(done, total);
        }
    }
    Ok(out)
}

pub fn similarity_relation(cos: f32, score: f32, a: &str, b: &str) -> SimilarityRelation {
    let different_count = {
        let (ca, cb) = (question_count(a), question_count(b));
        ca > 0 && cb > 0 && ca != cb
    };
    if score >= 0.98 && !different_count && cos >= 0.9 {
        SimilarityRelation::Same
    } else if score >= 0.85 && !different_count && cos >= 0.6 {
        SimilarityRelation::Variant
    } else if score >= 0.5 {
        SimilarityRelation::Partial
    } else if score >= 0.3 {
        SimilarityRelation::Related
    } else {
        SimilarityRelation::Different
    }
}

/// Top-N 相似题（HNSW/精确候选召回 + 结构化重排）。
pub fn similar_questions(
    db: &IndexDb,
    cfg: &LlmConfig,
    question_id: &str,
    n: usize,
) -> Result<Vec<SimilarHit>> {
    let Some(query) = db.get_embedding(question_id, cfg)? else {
        return Ok(Vec::new());
    };
    // 本题 LCS 通道签名（v0.41.0：签名通道用 clean_sig_text，与库存 sig 同源）
    let qtext = db
        .get_question(question_id)?
        .map(|r| clean_sig_text(&r.doc.body))
        .unwrap_or_default();
    let index = crate::similarity::SimilarityIndex::build(db, cfg)?;
    Ok(index
        .search(&query, &qtext, n, Some(question_id))
        .into_iter()
        .map(|(i, score)| {
            let (id, vector, sig) = index.entry(i);
            let cos = cosine(&query, vector);
            SimilarHit {
                id: id.to_string(),
                score,
                cosine: cos,
                relation: similarity_relation(cos, score, &qtext, sig),
            }
        })
        .collect())
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0f32;
    let mut na = 0f32;
    let mut nb = 0f32;
    for i in 0..a.len() {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_sig_text_strips_answer_and_math() {
        let body = "设 $f(x)=\\frac{1}{x}$，求极限 $$\\lim_{x\\to0} f(x)$$\n\n## 答案\n\n$0$\n\n## 解析\n\n因为…";
        let out = clean_sig_text(body);
        assert!(out.contains("设"), "题干应保留: {out}");
        assert!(out.contains("[f ( x ) = 1 x]"), "公式应提取变量签名: {out}");
        assert!(
            out.contains("[_ x 0 f ( x )]"),
            "行间公式签名（\\lim 命令丢弃、_ 结构保留）: {out}"
        );
        assert!(!out.contains("\\frac"), "LaTeX 命令应清除: {out}");
        assert!(!out.contains("## 答案"), "答案节应截掉: {out}");
        assert!(!out.contains("因为"), "解析节应截掉: {out}");
    }

    #[test]
    fn clean_sig_text_keeps_body_without_answer() {
        let body = "求 $x^2$ 的最小值，其中 $x>0$。";
        let out = clean_sig_text(body);
        assert!(out.contains("最小值"), "无答案时正文应完整保留: {out}");
        assert_eq!(out.matches("[公式]").count(), 0);
        assert!(out.contains("[x ^ 2]"), "签名应含变量: {out}");
        assert!(!out.contains('$'), "不应残留 $: {out}");
    }

    /// v0.26.6：近逐字中文题干（个别字不同/动词不同）LCS 覆盖率应显著高于 embedding 的 0.84。
    #[test]
    fn lcs_containment_near_identical_chinese() {
        let a = "对多元函数证明极限惟一性、局部有界性、局部保序性和局部夹逼性。";
        let b = "请叙述多元函数的极限唯一性、局部有界性、局部保序性和局部夹逼性。";
        let d = lcs_containment(a, b);
        assert!(d > 0.85, "近逐字文本 LCS 覆盖率应 >0.85: {d}");
        // 完全不同的题不应被抬升
        let c = lcs_containment(a, "计算三重积分 ∭_V (x²+y²) dxdydz，其中 V 为单位球。");
        assert!(c < 0.5, "不同题 LCS 覆盖率应低: {c}");
        // hybrid 取大：embedding 低分时由 LCS 兜底；cos 低门槛下不跑 DP
        assert_eq!(hybrid_score(0.84, a, b), d);
        assert_eq!(hybrid_score(0.97, a, b), 0.97);
        assert_eq!(hybrid_score(0.3, a, b), 0.3);
    }

    /// v0.26.7 回归：题量不同的部分重合题不能 100%（用户实测 4 小题 vs 1 小题给了 100%）。
    #[test]
    fn hybrid_penalizes_different_question_count() {
        // 题干：4 个公式块 vs 1 个 → 题量 4 vs 1
        let big = clean_sig_text("证明：(1) $y=\\sum_{n=0}^{\\infty}\\frac{x^{4n}}{(4n)!}$ 满足 $y^{(4)}=y$; (2) $y=\\sum_{n=0}^{\\infty}\\frac{x^{n}}{(n!)^2}$ 满足 $xy''+y'-y=0$。");
        let small = clean_sig_text(
            "证明：$y=\\sum_{n=0}^{\\infty}\\frac{x^{n}}{(n!)^2}$ 满足 $xy''+y'-y=0$",
        );
        let s = hybrid_score(0.95, &big, &small);
        assert!(s < 0.8, "题量不同的部分重合应 <0.8: {s}");
        assert!(s > 0.5, "仍应标为可能相关（共享小问逐字相同）: {s}");
        // 题量一致 → 不惩罚（同一个小问，写法差异）
        let same1 = clean_sig_text("设 $z=e^{x/y^2}$，验证 $2x\\frac{\\partial z}{\\partial x}+y\\frac{\\partial z}{\\partial y}=0$。");
        let same2 = clean_sig_text("设 z=e^{x/y^2}, 验证 2x z_x + y z_y = 0.");
        let s2 = hybrid_score(0.9, &same1, &same2);
        assert!(s2 > 0.8, "题量一致应接近 1: {s2}");
        // 公式骨架差异（v0.26.6 的 100% 撞车回归）：结构符保留后应低于 1.0
        let x1 = clean_sig_text("$xy''+y'-y=0$");
        let x2 = clean_sig_text("$y^{(4)}=y$");
        let s3 = lcs_containment(&x1, &x2);
        assert!(s3 < 0.99, "不同方程骨架不应 100%: {x1:?} vs {x2:?} = {s3}");
        // 完全相同 → 1.0
        assert_eq!(lcs_containment("求极限", "求极限"), 1.0);
    }

    /// v0.27.3 回归：单个公式的短题干 vs 长证明题，LCS containment 虚高 94.1%
    /// （用户实测 ∫xdx/(4+x²) vs 二重积分不等式）；连续命令名（\int\frac）不得泄漏进签名。
    #[test]
    fn hybrid_discounts_length_imbalance() {
        let short = clean_sig_text("$\\int\\frac{x dx}{4+x^{2}}$");
        let long = clean_sig_text(
            "证明不等式 $2\\pi(\\sqrt{17}-4) \\leqslant \\iint_{x^2+y^2\\leqslant 1} \\frac{dxdy}{\\sqrt{16+\\sin^2 x + \\sin^2 y}} \\leqslant \\frac{\\pi}{4}$。",
        );
        assert_eq!(
            short, "[x d x 4 + x ^ 2]",
            "连续命令应正确剔除、签名只留骨架: {short}"
        );
        assert!(!short.contains("frac"), "命令名不得泄漏进签名: {short}");
        // 文本分被打折到 0.5 以下，embedding（cos）主导
        let s = hybrid_score(0.55, &short, &long);
        assert!(s < 0.7, "长度悬殊的无关题不应再由文本分抬升: {s}");
        // 两题都长、真正近逐字时 LCS 仍兜底（v0.26.6 行为不变）
        let a = "对多元函数证明极限惟一性、局部有界性、局部保序性和局部夹逼性。";
        let b = "请叙述多元函数的极限唯一性、局部有界性、局部保序性和局部夹逼性。";
        assert!(
            hybrid_score(0.84, a, b) > 0.85,
            "近逐字长文本不受影响: {:?}",
            hybrid_score(0.84, a, b)
        );
    }

    /// v0.41.0 回归（用户实测）：二重积分不等式（长证明题）的相似题面板被两道无关
    /// 短计算题霸榜——∫sin³x/cos²x dx 92.0%、lim_{x→0}(cos x)^{1/x^2} 91.7%。
    /// 后者的签名只有 11 个内容字符，但 keep() 逐字符插空格、formula_sig 加 []，
    /// 带空格长度 24 恰好越过 v0.27.3 "lo < 24" 的门槛 → 长度失衡折扣被跳过。
    /// 修复：长度按内容字符（去空格/括号）计量。
    #[test]
    fn hybrid_discounts_padded_short_signature() {
        let long = clean_sig_text(
            "证明 $\\left\\{\\int_a^b \\mathrm{d} x\\left[\\int_c^d f(x, y) \\mathrm{d} y\\right]^2\\right\\}^{1 / 2} \\leqslant \\int_c^d \\mathrm{d} y\\left[\\int_a^b f^2(x, y) \\mathrm{d} x\\right]^{1 / 2}$, 其中 $f$ 是连续函数.",
        );
        let m1 = clean_sig_text("$\\int \\frac{\\sin ^3(x)}{\\cos ^2(x)} d x$");
        let m2 = clean_sig_text("$\\lim _{x \\rightarrow 0}(\\cos x)^{1 / x^2}$;");
        // 带空格长度 24（m2）/ 25（m1），内容字符远不足 24——旧计量下折扣被跳过
        assert_eq!(
            m2.chars().count(),
            24,
            "m2 带空格签名应恰为 24 字符（旧门槛漏网案例）: {m2:?}"
        );
        let text2 = discounted_text_score(&long, &m2);
        assert!(text2 < 0.5, "内容不足的短签名必须按长度比打折: {text2}");
        let text1 = discounted_text_score(&long, &m1);
        assert!(text1 < 0.6, "m1 同理: {text1}");
        // 混合分交给 embedding 主导，不再 90%+ 霸榜
        let s2 = hybrid_score(0.55, &long, &m2);
        assert!(s2 < 0.7, "折扣生效后混合分应变低: {s2}");
    }

    /// v0.41.0：embedding 输入改为规范化 LaTeX——同一公式的不同写法应产生同一字符串。
    #[test]
    fn clean_embed_text_normalizes_tex() {
        // \dfrac vs \frac、空白差异、\left \right、\mathrm{d} vs d
        let a = clean_embed_text("求 $\\dfrac{\\sin ^{3}(x)}{\\cos ^{2}(x)} \\mathrm{d} x$");
        let b = clean_embed_text("求 $\\int\\frac{\\sin^3(x)}{\\cos^2(x)}dx$");
        // 二者归一化后主体一致（a 无 \int、b 有，其余部分应逐字相同）
        let na = a.replace("$", "");
        let nb = b.replace("$", "");
        assert!(
            nb.contains("\\frac{\\sin^3(x)}{\\cos^2(x)}"),
            "归一化公式: {nb}"
        );
        assert!(
            na.contains("\\frac{\\sin^3(x)}{\\cos^2(x)}"),
            "归一化公式: {na}"
        );
        // \mathrm{d} → d、空白删除
        assert!(na.contains("\\sin^3(x)"), "空白应删除: {na}");
        assert!(!na.contains("mathrm"), "字体包装应 unwrap: {na}");
        assert!(!na.contains("\\left"), "排版命令应删除: {na}");
        // \(...\) 与 $...$ 统一为 $...$
        let c = clean_embed_text("\\(\\dfrac{1}{2}\\) 与 \\(x^2\\)");
        assert!(c.contains("$\\frac{1}{2}$"), "定界符统一: {c}");
        // 答案节仍截掉、正文空白折叠
        let d = clean_embed_text("求  $x^2$  的最值。\n\n## 答案\n\n$2$");
        assert_eq!(d, "求 $x^2$ 的最值。", "题干保留+空白折叠+答案截断: {d}");
    }

    /// v0.26.5 回归：不同公式题不能像 v0.26.4 那样统一占位后互相撞车。
    #[test]
    fn clean_sig_text_formulas_differ() {
        let a = clean_sig_text("设 $f(x,y)=\\int_0^{xy} e^{-t^2}dt$，求 $\\frac{x}{y}\\frac{\\partial^2 f}{\\partial x^2}$。");
        let b = clean_sig_text("设 $f(y/x)=\\frac{x^3}{(x^2+y^2)^{3/2}}$ $(x>0)$，求 $f(x)$。");
        assert_ne!(a, b, "两道题干签名不应相同:\n{a}\n{b}");
        assert!(
            a.contains("xy") || a.contains("x y"),
            "积分上限 xy 应保留: {a}"
        );
        assert!(b.contains("x ^ 3"), "分子 x^3 应保留: {b}");
        // 命令写法差异被抹平：\dfrac 与 \frac 提取结果一致
        let c = clean_sig_text("$\\dfrac{x}{y}$");
        let d = clean_sig_text("$\\frac{x}{y}$");
        assert_eq!(c, d, "\\dfrac 与 \\frac 签名应一致: {c} vs {d}");
    }

    #[test]
    fn cosine_basic() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[0.0, 1.0]).abs()) < 1e-6);
        assert!(cosine(&[1.0, 1.0], &[1.0, 0.0]) > 0.7);
    }
}
