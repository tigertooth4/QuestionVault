use crate::model::{QuestionDoc, QuestionMeta};
use anyhow::{Context, Result};

/// 解析 `---\n<yaml>\n---\n\n<body>` 格式的题目文件。
pub fn parse_question(text: &str) -> Result<QuestionDoc> {
    if let Some(rest) = text.strip_prefix("---") {
        let rest = rest.strip_prefix('\n').context("frontmatter 格式错误")?;
        let end = rest
            .find("\n---")
            .context("frontmatter 未闭合（缺少 --- 结束行）")?;
        let yaml = &rest[..end];
        let after = &rest[end + 4..];
        let body = after.strip_prefix('\n').unwrap_or(after).to_string();
        let meta: QuestionMeta = serde_yaml::from_str(yaml).context("frontmatter YAML 解析失败")?;
        Ok(QuestionDoc { meta, body })
    } else {
        Ok(QuestionDoc {
            meta: QuestionMeta::default(),
            body: text.to_string(),
        })
    }
}

/// 序列化回文件格式（frontmatter + 正文）。
pub fn render_question(doc: &QuestionDoc) -> String {
    let yaml = serde_yaml::to_string(&doc.meta).unwrap_or_default();
    format!("---\n{yaml}---\n\n{}", doc.body.trim_start_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let text = "---\nid: abc123\ntype: 计算题\nchapter: 极限\ndifficulty: 3\nknowledge: [夹逼定理, 数列极限]\nhas_tikz: true\n---\n\n求极限 $$\\lim_{n\\to\\infty}\\cdots$$\n\n## 答案\n\n由夹逼定理……\n";
        let doc = parse_question(text).unwrap();
        assert_eq!(doc.meta.id, "abc123");
        assert_eq!(doc.meta.qtype.as_deref(), Some("计算题"));
        assert_eq!(doc.meta.knowledge.len(), 2);
        assert!(doc.body.contains("求极限"));
        let out = render_question(&doc);
        let doc2 = parse_question(&out).unwrap();
        assert_eq!(doc2.meta.id, doc.meta.id);
        assert_eq!(doc2.meta.has_tikz, true);
    }

    #[test]
    fn plain_markdown_no_frontmatter() {
        let doc = parse_question("# 标题\n正文").unwrap();
        assert!(doc.meta.id.is_empty());
        assert_eq!(doc.body, "# 标题\n正文");
    }
}
