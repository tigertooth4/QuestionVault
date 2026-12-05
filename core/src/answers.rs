//! 参考答案生成与转写（v0.24.0）。
//!
//! - 导入时只对原文已含答案的题目转写答案（见 pipeline）；原文无答案的题目
//!   答案留空，由本模块的「批量生成答案」按需用大语言模型补写。
//! - 「编辑时导入答案」支持粘贴答案代码（LaTeX/Markdown 混排）或答案截图，
//!   由 LLM 转写为 Markdown 后写入题目的 `## 答案` 小节。

use crate::db::IndexDb;
use crate::export::split_answer;
use crate::frontmatter;
use crate::llm::{LlmClient, Message};
use crate::model::{today, LlmConfig};
use crate::vault::Vault;
use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

/// 生成答案用的提示词：从题干独立求解，输出 Markdown。
const GEN_PROMPT: &str = r#"你是大学数学/专业课的解题专家。给定一道题的题干（Markdown，可能含 LaTeX 公式），请独立求解并给出完整、规范的参考答案。

要求：
1. 答案用 Markdown 输出，数学公式用 LaTeX：行内 $...$，普通行间公式 $$...$$；align/align*/alignat/gather/multline 等独立显示环境用 \[...\]，不要用 $$ 包裹；删除 \displaylimits。
2. 解题步骤完整：写出关键推导、依据的定理/性质，最后明确给出结论。
3. 只输出答案正文，不要输出题目复述、不要加「参考答案」之类标题、不要包裹 JSON 或代码块。
4. 若题干信息不足以下定论，给出在常规教材约定下的合理解答并简述假设。"#;

/// 文本答案（LaTeX/Markdown 代码）转写提示词。
const TEXT_TRANSCRIBE_PROMPT: &str = r#"用户粘贴了一段参考答案的原始代码（可能是 LaTeX 片段、Markdown、或两者混排）。请把它转写为干净的 Markdown 参考答案：

1. 数学公式保留 LaTeX：行内 $...$，普通行间公式 $$...$$；align/align*/alignat/gather/multline 等独立显示环境用 \[...\]，不要用 $$ 包裹；删除 \displaylimits。
2. 去掉与解题无关的排版命令（如 \qquad 调整、颜色、字体命令），保留数学内容。
3. enumerate/itemize 转为 Markdown 列表。
4. 只输出转写后的 Markdown 答案正文，不要解释、不要包裹代码块。"#;

/// 截图答案转写提示词（配合视觉模型）。
const IMAGE_TRANSCRIBE_PROMPT: &str = r#"这是一张参考答案的截图（手写或印刷）。请把其中的答案内容完整转写为 Markdown：

1. 数学公式用 LaTeX：行内 $...$，普通行间公式 $$...$$；align/align*/alignat/gather/multline 等独立显示环境用 \[...\]，不要用 $$ 包裹；删除 \displaylimits。逐字忠实转写，不要概括。
2. 保留解题步骤的结构（分步、编号小问对应清楚）。
3. 图表若无法转写，用 [图] 占位并简述图中内容。
4. 只输出转写后的 Markdown 答案正文，不要解释。"#;

/// 把答案 Markdown 写入题目 body 的 `## 答案` 小节（已有小节则替换其内容）。
pub fn set_answer_section(body: &str, answer_md: &str) -> String {
    let (stem, _) = split_answer(body);
    format!("{}\n\n## 答案\n\n{}", stem.trim_end(), answer_md.trim())
}

/// 编辑时：把粘贴的文本答案（代码）转写为 Markdown 答案。无状态，不读写题库。
pub fn transcribe_answer_text(cfg: &LlmConfig, text: &str) -> Result<String> {
    let client = LlmClient::new(cfg.clone())?;
    let msgs = [
        Message::text("system", TEXT_TRANSCRIBE_PROMPT),
        Message::text("user", text),
    ];
    clean_answer(&client.chat(&cfg.model, &msgs, false)?)
}

/// 编辑时：把答案截图（data URL）转写为 Markdown 答案。无状态，不读写题库。
pub fn transcribe_answer_image(cfg: &LlmConfig, image_data_url: &str) -> Result<String> {
    let client = LlmClient::new(cfg.clone())?;
    let msgs = [
        Message::text("system", IMAGE_TRANSCRIBE_PROMPT),
        Message::vision("请转写这张答案截图。", &[image_data_url.to_string()]),
    ];
    clean_answer(&client.chat(&cfg.vision_model, &msgs, false)?)
}

fn clean_answer(raw: &str) -> Result<String> {
    let mut s = raw.trim().to_string();
    // 去掉模型偶尔包裹的 ```markdown 代码块
    if s.starts_with("```") {
        if let Some(inner) = s.strip_prefix("```markdown") {
            s = inner.trim_start().to_string();
        } else if let Some(inner) = s.strip_prefix("```md") {
            s = inner.trim_start().to_string();
        } else if let Some(inner) = s.strip_prefix("```") {
            s = inner.trim_start().to_string();
        }
        if s.ends_with("```") {
            s = s[..s.len() - 3].trim_end().to_string();
        }
    }
    if s.is_empty() {
        anyhow::bail!("模型未返回有效答案内容");
    }
    Ok(crate::ocr::normalize_ocr_math(&s))
}

pub struct AnswerGenReport {
    /// 成功生成答案的题数
    pub generated: u32,
    /// 已有答案而跳过的题数
    pub skipped: u32,
    /// 失败的题（题号 + 原因）
    pub errors: Vec<String>,
}

/// 批量为题目生成参考答案（大语言模型）。只处理答案为空的题目；
/// 已有答案（无论人工还是 AI）的题目跳过。每题写回 question.md 并重建索引项。
/// on_progress(done, total, message) 用于前端进度展示。
pub fn generate_answers(
    vault: &Vault,
    db: &IndexDb,
    cfg: &LlmConfig,
    ids: &[String],
    on_progress: impl Fn(u32, u32, &str),
) -> Result<AnswerGenReport> {
    let client = LlmClient::new(cfg.clone()).context("无法初始化大语言模型客户端")?;
    let total = ids.len() as u32;
    let mut generated = 0u32;
    let mut skipped = 0u32;
    let mut errors: Vec<String> = Vec::new();

    for (i, id) in ids.iter().enumerate() {
        let done = i as u32;
        on_progress(
            done,
            total,
            &format!("正在生成答案（{}/{total}）…", done + 1),
        );
        let rec = match db.get_question(id) {
            Ok(Some(r)) => r,
            Ok(None) => {
                errors.push(format!("{id}：题目不存在"));
                continue;
            }
            Err(e) => {
                errors.push(format!("{id}：读取失败（{e:#}）"));
                continue;
            }
        };
        let (_, existing) = split_answer(&rec.doc.body);
        if !existing.is_empty() {
            skipped += 1;
            continue;
        }
        let (stem, _) = split_answer(&rec.doc.body);
        let stem_short: String = stem.chars().take(60).collect();
        let outcome = (|| -> Result<()> {
            let msgs = [
                Message::text("system", GEN_PROMPT),
                Message::text("user", &format!("题目：\n{stem}")),
            ];
            let answer = clean_answer(&client.chat(&cfg.model, &msgs, false)?)?;
            let mut doc = rec.doc.clone();
            doc.body = set_answer_section(&doc.body, &answer);
            doc.meta.answer_ai_generated = true;
            doc.meta.updated = Some(today());
            let path: PathBuf = vault.questions_dir().join(&rec.relpath);
            fs::write(&path, frontmatter::render_question(&doc))?;
            let (mt, sz) = fs::metadata(&path)
                .map(|md| {
                    let mt = md
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    (mt, md.len() as i64)
                })
                .unwrap_or((0, 0));
            db.upsert_question_meta(&rec.relpath, &doc, mt, sz)?;
            Ok(())
        })();
        match outcome {
            Ok(()) => generated += 1,
            Err(e) => errors.push(format!("{stem_short}…：{e:#}")),
        }
    }
    on_progress(total, total, "完成");
    Ok(AnswerGenReport {
        generated,
        skipped,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_answer_appends_section() {
        let out = set_answer_section("求 $1+1$。\n\n## 答案\n\n2", "### 推导\n\n$1+1=2$");
        assert!(out.starts_with("求 $1+1$。"));
        assert_eq!(out.matches("## 答案").count(), 1);
        assert!(out.ends_with("$1+1=2$"));
    }

    #[test]
    fn set_answer_replaces_existing() {
        let out = set_answer_section("题干\n\n## 答案\n\n旧答案", "新答案");
        assert!(out.contains("## 答案"));
        assert!(!out.contains("旧答案"));
        assert!(out.ends_with("新答案"));
    }

    #[test]
    fn set_answer_adds_when_missing() {
        let out = set_answer_section("只有题干", "答案内容");
        assert!(out.contains("只有题干\n\n## 答案\n\n答案内容"));
    }
}
