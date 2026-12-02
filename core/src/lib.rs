//! QuestionVault 核心库（纯 Rust，不依赖 Tauri，可单独测试）。
//!
//! 设计要点：
//! - Markdown 文件（每题一个文件夹）是真相源，SQLite 只是可重建的派生索引；
//! - 索引自带 CJK bigram 分词，中文检索不依赖外部 tokenizer；
//! - AI 导入管线 = 视觉模型转写 → 分段 → 结构化 → inbox 人工确认队列；
//! - LLM 通道为 OpenAI 兼容接口（API key），MCP 交互助手在应用层另行接入。

pub mod agent;
pub mod answers;
pub mod bins;
pub mod chapters;
pub mod compose;
pub mod db;
pub mod embed;
pub mod export;
pub mod frontmatter;
#[cfg(not(target_os = "ios"))]
pub mod git;
pub mod llm;
pub mod model;
pub mod ocr;
pub mod ocr_server;
pub mod pipeline;
pub mod similarity;
pub mod sync;
pub mod tikz;
pub mod tokenize;
pub mod vault;

pub use model::*;
pub use vault::{AppSettings, RegisteredVault, Vault, VaultLock};
