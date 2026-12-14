//! 题库智能助手（v0.34.0：读写 agent + 权限门）。
//!
//! 设计要点（与项目架构决策一致，见 README 路线图「智能助手」）：
//! - 工具实现为纯 core 函数，输入输出可序列化、不依赖 Tauri，将来可包 MCP server 适配层；
//! - v0.34.0 起开放写工具（改元数据/正文、移动、重命名、删除、图片整理），
//!   全部经过权限门：readonly = 不开放写工具；ask = 影响题数超过阈值
//!   （或删除类操作）先弹窗征得用户同意；yolo = 全部自动执行；
//! - 一轮中如有写操作，结束后按设置自动或询问后 git 提交（信息带「助手：」前缀）；
//! - 对话在后台线程跑（Tauri 命令层 spawn），进度/增量/审批请求经事件推给前端；
//! - 上下文管理：系统提示 + 最近 N 条消息；工具结果超长时截断。

use crate::chapters;
use crate::db::IndexDb;
use crate::frontmatter;
#[cfg(not(target_os = "ios"))]
use crate::git;
use crate::llm::{LlmClient, Message};
use crate::model::SearchFilter;
use crate::vault::Vault;
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// 助手推送给前端的事件（单一事件名 `assistant-event`，按 kind 区分）。
#[derive(Debug, Clone, Serialize)]
pub struct AgentEvent {
    /// "delta"（增量正文）| "tool"（调用了某工具）| "approval"（写操作待用户批准）
    /// | "done"（本轮回答完成）| "error"
    pub kind: String,
    /// delta/done 时携带的文本片段
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// tool 时携带的工具名
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// tool 时的参数摘要（JSON 字符串，已截断）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_args: Option<String>,
    /// error 时携带的错误信息
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// approval 时的请求 id（前端 assistant_approve 回传）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<u64>,
    /// approval 时的人类可读摘要
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// approval 时的受影响题数
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected: Option<u32>,
    /// approval 时的受影响题目 id 示例（最多 5 个）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_ids: Option<Vec<String>>,
    /// v0.35.0 approval 时的附加详情（如待执行的 Python 脚本全文，已截断）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

fn ev(kind: &str) -> AgentEvent {
    AgentEvent {
        kind: kind.into(),
        text: None,
        tool: None,
        tool_args: None,
        error: None,
        approval_id: None,
        summary: None,
        affected: None,
        sample_ids: None,
        detail: None,
    }
}

/// 一轮工具调用里的最大自动执行轮数（防模型死循环烧 token）。
/// v0.34.0：6 → 10（写流程常为 搜索→读题→改写 多轮串联）。
/// 单轮工具调用轮数安全上限（v0.35.4 从 10 放宽到 30）：
/// 批量清洗/分批处理需要多次 run_python，10 轮会误杀正常任务；
/// 真正的死循环由 LOOP_REPEAT_LIMIT 的「同调用连续重复」检测拦截。
const MAX_TOOL_ROUNDS: usize = 30;
/// 同一个（工具名 + 参数）连续重复达到此次数 → 判定模型陷入循环，立即终止。
const LOOP_REPEAT_LIMIT: usize = 3;

/// 循环检测：记录上一次调用并返回本次连续重复次数（换调用即归零）。
fn track_repeat(
    last: &mut Option<(String, String)>,
    repeat: &mut usize,
    name: &str,
    args: &str,
) -> usize {
    match last {
        Some((ln, la)) if ln == name && la == args => *repeat += 1,
        _ => {
            *last = Some((name.to_string(), args.to_string()));
            *repeat = 1;
        }
    }
    *repeat
}
/// 上下文保留的消息条数（系统提示不算）。
const MAX_CONTEXT_MESSAGES: usize = 40;
/// 工具结果的最大字符数（超出截断并标注，保护上下文）。
/// v0.47.4：6000 → 16000，避免大题库章节清单被截断导致助手误报总数。
const TOOL_RESULT_CAP: usize = 16000;

/// 写工具名单（权限门只对这些工具生效）。run_python 仅在开启 python_enabled 时开放。
/// v0.41.3 起追加待入库题写工具（作用于 inbox/ 下尚未入库的题；编辑 ≠ 入库）。
const WRITE_TOOLS: [&str; 9] = [
    "update_question_meta",
    "update_question_body",
    "rename_question",
    "move_questions",
    "delete_questions",
    "move_question_image",
    "run_python",
    "update_inbox_question_meta",
    "update_inbox_question_body",
];

/// 审批请求 id 序列（进程内单调递增）。
static APPROVAL_SEQ: AtomicU64 = AtomicU64::new(1);

/// 助手写权限模式（v0.34.0 权限门）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    /// 不开放写工具
    ReadOnly,
    /// 影响题数 > 阈值（或删除类操作）时逐次征求用户同意
    Ask(u32),
    /// 写操作全部自动执行（git 提交仍按 git 设置走）
    Yolo,
}

impl WriteMode {
    /// 从设置解析；缺省 ask + 阈值 5。
    pub fn from_config(mode: Option<&str>, threshold: Option<u32>) -> Self {
        match mode.unwrap_or("ask") {
            "yolo" => WriteMode::Yolo,
            "readonly" => WriteMode::ReadOnly,
            _ => WriteMode::Ask(threshold.unwrap_or(5).max(1)),
        }
    }

    pub fn is_readonly(&self) -> bool {
        matches!(self, WriteMode::ReadOnly)
    }
}

/// 写操作审批请求（经 assistant-event kind="approval" 推给前端）。
#[derive(Debug, Clone, Serialize)]
pub struct ApprovalRequest {
    pub id: u64,
    pub tool: String,
    pub summary: String,
    pub affected: u32,
    pub sample_ids: Vec<String>,
    /// v0.35.0 附加详情（如待执行 Python 脚本全文，已截断 4000 字符）
    pub detail: Option<String>,
}

/// 一轮结束后的 git 提交询问载荷（经 assistant-event kind="git-ask"）。
#[derive(Debug, Clone, Serialize)]
pub struct GitAsk {
    pub changed: u32,
    pub summary: String,
}

/// 一轮对话的外部钩子（Tauri 层注入；core 侧可测试替身）。
pub struct AgentHooks<'a> {
    pub mode: WriteMode,
    /// 阻塞式权限询问：把 ApprovalRequest 推给前端并等待答复（true = 允许执行）。
    pub approve: &'a dyn Fn(ApprovalRequest) -> bool,
    /// 本轮有写操作时，结束后询问是否 git 提交（true = 提交）。
    pub ask_git_commit: &'a dyn Fn(GitAsk) -> bool,
    /// 设置里的「自动提交」：为 true 时跳过询问直接提交。
    pub git_auto_commit: bool,
    /// v0.35.0 开放 run_python 脚本工具（设置里开启；ask 模式下执行前永远要确认）。
    pub python_enabled: bool,
    /// 写操作完成后通知前端刷新题库视图。
    pub on_vault_changed: &'a dyn Fn(),
}

/// 一轮的执行结果：写操作统计 + 可选的 git 提交短哈希。
#[derive(Debug, Clone, Default)]
pub struct TurnOutcome {
    pub changed: u32,
    /// 供 git 提交信息/前端展示的人类可读摘要（如「移动 12 题到 第三章」）
    pub summary: String,
    pub git_short: Option<String>,
}

/// 本轮写操作累计（git 提交信息素材）。
#[derive(Default)]
pub struct WriteLog {
    changed: u32,
    parts: Vec<String>,
}

impl WriteLog {
    fn add(&mut self, n: u32, part: String) {
        if n > 0 {
            self.changed += n;
            self.parts.push(part);
        }
    }
    fn summary(&self) -> String {
        self.parts.join("；")
    }
}

pub const SYSTEM_PROMPT: &str = r#"你是 QuestionVault 集题（本地优先的大学课程题库应用）的内置智能助手。

题库结构：
- Markdown 文件是真相源：每题一个文件夹 questions/<章节>/<id>/，内含 question.md（frontmatter 元数据 + 题干/答案）与图片文件；
- frontmatter 含：题型 type、来源 source、章节 chapter、知识点 knowledge、难度 difficulty(1-5)、分值 score、关键词 keywords、has_images 等；
- 每道题以「## 答案」小节分隔题干与答案。

界面选中（用户在界面里勾选的题）：
- 用户消息若以【界面选中】开头，表示发送时用户在题库管理界面勾选了一组题；块内是每题的完整 id（32 位十六进制）与元数据预览，末尾附完整 id 列表；
- 用户说的"选中的题 / 这些题 / 勾选的题"即指该列表——直接对这些 id 调用写工具，无需再用 search_questions 圈定；
- 预览可能截断（只列前若干题），以完整 id 列表为准；消息里没有【界面选中】块 = 没有选中，需要圈定时用搜索工具；
- 用户消息若以【待入库选中】开头，表示发送时用户在待入库列表勾选了一组**尚未入库**的题；块内直接贴出每题题干（带 batch/question_id）。这些题不在索引中，search_questions 找不到它们，要用专用写工具 update_inbox_question_meta / update_inbox_question_body（参数 key = 块里的 batch/question_id）修改其 frontmatter 或正文；**编辑不等于入库**，入库/删除由用户在界面操作；改写正文时不得虚构答案——原题没有「## 答案」小节就不要新增答案，有则必须保留。

你已获得题库写权限（受权限门约束）：
- 可先调用搜索/读题工具圈定范围，再调用写工具执行修改；
- 影响范围小的批量操作会直接执行；影响范围大（超过用户在设置里指定的题数阈值）或删除类操作会先弹窗征得用户确认；
- 若用户开启了只读模式，写工具不可用——此时只帮用户圈定范围并说明改法；
- 若用户开启了 YOLO 模式，写操作全部自动执行；
- 无论哪种模式，一批写操作完成后都会按用户设置自动或询问后记录到 git 版本历史，随时可以回溯恢复；
- 若开放了 Python 脚本权限（run_python 工具），可用脚本做专用写工具覆盖不了的批量处理；脚本在题库根目录下运行（环境变量 VAULT_ROOT），执行前会展示给用户审查；**已开启时应直接调用 run_python 执行，不要在回答里只贴脚本文本**；若工具返回「未在设置中开启」，说明权限未开，告知用户去设置里开启，不要假装已经执行；
- 写操作完成后应向用户简要汇报：做了什么、影响了多少题、是否已记入版本历史。

回答要求：
- 使用中文，简洁准确；
- 数学公式用 LaTeX（$...$ / $$...$$）；
- 引用题目时给出 id（32 位十六进制）与章节，方便用户定位；
- 题库总数一律以 vault_overview 的 question_count 为准；章节清单或搜索列表若标注「已截断」，只说明可见部分，不得把截断清单求和当作总数；
- 工具结果不足以回答时，明确说"题库中没有找到"，不要编造。"#;

/// v0.39.2 「界面选中」上下文的上限：元数据预览条数 / 完整 id 列表条数。
const SELECTION_PREVIEW_CAP: usize = 100;
const SELECTION_ID_CAP: usize = 1000;

/// v0.39.2 构造「界面选中」上下文块：用户在题库管理界面勾选的题目，
/// 由命令层随 user 消息一起发给模型（拼在消息开头），使其能直接对选中题调用写工具。
/// 纯只读函数，方便单测；ids 为空返回空串（调用方不拼块）。
pub fn build_selection_context(ids: &[String], db: &IndexDb) -> Result<String> {
    // 去重保序（同一题反复勾选/全选不会重复出现）
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<&String> = ids.iter().filter(|id| seen.insert(id.as_str())).collect();
    if ids.is_empty() {
        return Ok(String::new());
    }
    let summaries = db.summaries_by_ids(&ids.iter().map(|s| s.to_string()).collect::<Vec<_>>())?;
    let missing = ids.len() - summaries.len();

    let mut out = String::new();
    out.push_str(&format!(
        "【界面选中】用户在题库管理界面勾选了 {} 道题。\
         用户说的\"选中的题/这些题/勾选的题\"即指下列题目：直接对它们的 id 调用写工具，\
         无需再搜索圈定。每题一行（完整 id | 章节 | 题型 | 难度 | 片段）：\n",
        ids.len()
    ));
    for (i, s) in summaries.iter().take(SELECTION_PREVIEW_CAP).enumerate() {
        let snippet: String = s.snippet.chars().take(40).collect();
        out.push_str(&format!(
            "{}. {} | {} | {} | {} | {}\n",
            i + 1,
            s.id,
            s.chapter.as_deref().unwrap_or("未分类"),
            s.qtype.as_deref().unwrap_or("未标题型"),
            s.difficulty
                .map(|d| format!("难度{d}"))
                .unwrap_or_else(|| "无难度".into()),
            snippet.replace('\n', " ")
        ));
    }
    if summaries.len() > SELECTION_PREVIEW_CAP {
        out.push_str(&format!(
            "…（预览仅列前 {SELECTION_PREVIEW_CAP} 题，共 {} 题，以下完整 id 列表为准）\n",
            summaries.len()
        ));
    }
    out.push_str("完整 id 列表（按勾选顺序）：\n");
    let id_list: Vec<&str> = ids
        .iter()
        .take(SELECTION_ID_CAP)
        .map(|s| s.as_str())
        .collect();
    out.push_str(&id_list.join(", "));
    out.push('\n');
    if ids.len() > SELECTION_ID_CAP {
        out.push_str(&format!(
            "…（选中 {} 题超过 {SELECTION_ID_CAP} 上限，仅提供前 {SELECTION_ID_CAP} 个 id，建议分批处理）\n",
            ids.len()
        ));
    }
    if missing > 0 {
        out.push_str(&format!(
            "（注：其中 {missing} 个 id 未在索引中找到，可能已被删除，已忽略）\n"
        ));
    }
    Ok(out)
}

/// v0.41.2 待入库选中块里每题题干的字符上限（控 token；超出截断并标注）。
const INBOX_STEM_CAP: usize = 800;

/// v0.41.2 待入库选中上下文块：用户在待入库列表勾选的题（尚未入库，不在索引中）。
/// keys 格式 "batch/question_id"（与前端勾选键一致）；题干从 inbox 目录读取并截掉答案节。
pub fn build_inbox_selection_context(
    keys: &[String],
    vault: &crate::vault::Vault,
) -> Result<String> {
    let mut seen = std::collections::HashSet::new();
    let keys: Vec<&String> = keys.iter().filter(|k| seen.insert(k.as_str())).collect();
    if keys.is_empty() {
        return Ok(String::new());
    }
    let mut items: Vec<(String, String)> = Vec::new(); // (key, 题干)
    let mut missing = 0usize;
    for key in &keys {
        let (batch, qid) = match key.split_once('/') {
            Some(p) => p,
            None => {
                missing += 1;
                continue;
            }
        };
        let md = vault
            .inbox_dir()
            .join(batch)
            .join(format!("q_{qid}"))
            .join("question.md");
        let text = match std::fs::read_to_string(&md) {
            Ok(t) => t,
            Err(_) => {
                missing += 1;
                continue;
            }
        };
        // 去 frontmatter（若在），截掉答案节，限量
        let body = match text.split_once("\n---\n") {
            Some((fm, rest)) if fm.starts_with("---") => rest,
            _ => text.as_str(),
        };
        let stem = match body.find("\n## 答案") {
            Some(idx) => &body[..idx],
            None => body,
        };
        let stem: String = stem.chars().take(INBOX_STEM_CAP).collect();
        items.push((key.to_string(), stem.trim().replace('\n', " ")));
    }
    let mut out = String::new();
    out.push_str(&format!(
        "【待入库选中】用户在待入库（尚未入库确认）列表勾选了 {} 道题。\
         这些题**不在题库索引中**：search_questions 按 id 找不到它们；要修改它们，\
         用写工具 update_inbox_question_meta / update_inbox_question_body，参数 key 用下面的 batch/question_id。\
         每题题干已贴在下方，用户说的\"选中的待入库题/勾选的题/这些题\"即指此列表：\n",
        items.len()
    ));
    for (i, (key, stem)) in items.iter().enumerate() {
        out.push_str(&format!("{}. [{}] {}\n", i + 1, key, stem));
    }
    out.push_str("完整列表（batch/question_id，按勾选顺序）：\n");
    let list: Vec<&str> = items
        .iter()
        .take(SELECTION_ID_CAP)
        .map(|(k, _)| k.as_str())
        .collect();
    out.push_str(&list.join(", "));
    out.push('\n');
    if missing > 0 {
        out.push_str(&format!(
            "（注：其中 {missing} 个未在待入库目录中找到，可能已入库或删除，已忽略）\n"
        ));
    }
    Ok(out)
}

/// 工具 schema：只读工具 + （非 readonly 模式下的）写工具（OpenAI tools JSON 格式）。
/// python_enabled 为 true 时追加 run_python（v0.35.0）。
pub fn tool_schemas(mode: &WriteMode, python_enabled: bool) -> serde_json::Value {
    let mut tools = serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "vault_overview",
                "description": "题库概览：题目总数（question_count 为权威总数）、一级章节分布、题型、来源分布；完整章节路径另用 list_chapters",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_chapters",
                "description": "列出全部章节及各自题目数（章节用 一级/二级 分层路径表示）",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_questions",
                "description": "按关键词全文搜索题目（中文按 bigram 分词，支持 LaTeX 内容）。返回精简列表：id/章节/题型/难度/片段。修改类任务用它圈定范围。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "搜索关键词，如 W9、拉格朗日；空串 = 全部" },
                        "chapter": { "type": "string", "description": "可选，限定章节（前缀匹配，含下级）" },
                        "limit": { "type": "integer", "description": "返回条数，默认 10，最多 30" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_question",
                "description": "读取一道题的完整内容（frontmatter + 正文 + 答案）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "题目 id（search_questions 返回的 32 位十六进制）" }
                    },
                    "required": ["id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_question_images",
                "description": "列出某道题目文件夹内的图片文件名（png/jpg/webp/gif/svg）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "题目 id" }
                    },
                    "required": ["id"]
                }
            }
        }
    ]);
    if mode.is_readonly() {
        return tools;
    }
    let write_tools = serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "update_question_meta",
                "description": "批量修改一组题目的元数据（frontmatter）。可改：chapter（移动到该章节，空串或「未分类」= 移出章节）、qtype、difficulty(1-5，null=清除)、source（null=清除）、source_detail、keywords（数组，整体替换）、knowledge（知识点数组，整体替换）、score（分值，null=清除）。会更新文件的 updated 日期。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ids": { "type": "array", "items": { "type": "string" }, "description": "题目 id 列表（建议先用 search_questions 圈定）" },
                        "fields": {
                            "type": "object",
                            "description": "要修改的字段；未出现的字段保持不变",
                            "properties": {
                                "chapter": { "type": "string", "description": "目标章节路径，如 高等数学/微分；空串=未分类" },
                                "qtype": { "type": "string" },
                                "difficulty": { "type": ["integer", "null"], "description": "1-5；null=清除" },
                                "source": { "type": ["string", "null"], "description": "null=清除" },
                                "source_detail": { "type": ["string", "null"] },
                                "keywords": { "type": "array", "items": { "type": "string" } },
                                "knowledge": { "type": "array", "items": { "type": "string" } },
                                "score": { "type": ["number", "null"], "description": "null=清除" }
                            }
                        }
                    },
                    "required": ["ids", "fields"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_question_body",
                "description": "整体替换一道题的正文（frontmatter 不动）。新正文必须保留「## 答案」小节（若原题有答案）。用于统一改写格式、删除前缀等。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "body": { "type": "string", "description": "完整新正文（Markdown）" }
                    },
                    "required": ["id", "body"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_inbox_question_meta",
                "description": "修改一道待入库题（尚未入库确认，不在索引中）的 frontmatter 元数据。key = 待入库选中块里的 batch/question_id。可改：chapter（会被约束到题库现有章节，无法归入则清空）、qtype、difficulty(1-5，null=清除)、source（null=清除）、source_detail、keywords（数组，整体替换）、knowledge（知识点数组，整体替换）、score（分值，null=清除）。编辑不等于入库，入库由用户在界面操作。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string", "description": "batch/question_id，来自【待入库选中】块" },
                        "fields": {
                            "type": "object",
                            "description": "要修改的字段；未出现的字段保持不变",
                            "properties": {
                                "chapter": { "type": "string", "description": "目标章节路径；空串=未分类；会被约束到现有章节" },
                                "qtype": { "type": "string" },
                                "difficulty": { "type": ["integer", "null"], "description": "1-5；null=清除" },
                                "source": { "type": ["string", "null"], "description": "null=清除" },
                                "source_detail": { "type": ["string", "null"] },
                                "keywords": { "type": "array", "items": { "type": "string" } },
                                "knowledge": { "type": "array", "items": { "type": "string" } },
                                "score": { "type": ["number", "null"], "description": "null=清除" }
                            }
                        }
                    },
                    "required": ["key", "fields"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_inbox_question_body",
                "description": "整体替换一道待入库题的正文（frontmatter 不动）。key = batch/question_id。新正文必须保留「## 答案」小节（若原题有答案）；原题没有答案的不得虚构新增。用于修订 OCR 错字、统一格式等。编辑不等于入库。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string", "description": "batch/question_id，来自【待入库选中】块" },
                        "body": { "type": "string", "description": "完整新正文（Markdown，含题干与可选的 ## 答案 小节）" }
                    },
                    "required": ["key", "body"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "rename_question",
                "description": "重命名一道题的目录/id（题目文件夹名即 id）。新 id 不能与已有题目重复，只能含中英文、数字、-、_，最长 64 字符。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "new_id": { "type": "string" }
                    },
                    "required": ["id", "new_id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "move_questions",
                "description": "把一批题目移动到目标章节（移动文件夹并改写 frontmatter 的 chapter）。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ids": { "type": "array", "items": { "type": "string" } },
                        "chapter": { "type": "string", "description": "目标章节路径；空串=未分类" }
                    },
                    "required": ["ids", "chapter"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "delete_questions",
                "description": "删除一组题目（删除整个题目文件夹）。高风险：ask 模式下无论数量多少都需要用户确认。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ids": { "type": "array", "items": { "type": "string" }, "description": "要删除的题目 id 列表" }
                    },
                    "required": ["ids"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "move_question_image",
                "description": "把一道题文件夹里的某张图片移动到题库内的固定文件夹（如 assets/images），并同步改写正文里的图片引用路径。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "image": { "type": "string", "description": "图片文件名（list_question_images 获得）" },
                        "target_dir": { "type": "string", "description": "题库根目录下的目标文件夹，如 assets/images" }
                    },
                    "required": ["id", "image", "target_dir"]
                }
            }
        }
    ]);
    tools
        .as_array_mut()
        .unwrap()
        .extend(write_tools.as_array().unwrap().clone());
    if python_enabled {
        tools.as_array_mut().unwrap().push(serde_json::json!({
            "type": "function",
            "function": {
                "name": "run_python",
                "description": "生成并用 python3 执行一段 Python 脚本（工作目录 = 题库根目录，环境变量 VAULT_ROOT 为根目录绝对路径）。适合专用写工具覆盖不了的批量处理（正则清洗正文、批量重命名、图片整理、自定义统计）。脚本最长 60 秒；输出（stdout/stderr）会作为工具结果返回。高风险：脚本可任意读写题库文件，ask 模式下执行前永远会弹窗给用户审查脚本。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "script": { "type": "string", "description": "完整 Python 脚本源码" }
                    },
                    "required": ["script"]
                }
            }
        }));
    }
    tools
}

/// 执行一个只读工具，返回作为 tool message 内容的字符串（JSON）。
pub fn execute_tool(name: &str, args: &str, vault: &Vault, db: &IndexDb) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args).with_context(|| format!("工具 {name} 的参数不是合法 JSON"))?;
    let out = match name {
        "vault_overview" => tool_vault_overview(vault, db)?,
        "list_chapters" => tool_list_chapters(db)?,
        "search_questions" => tool_search(&args, db)?,
        "get_question" => tool_get_question(&args, db)?,
        "list_question_images" => tool_list_images(vault, &args, db)?,
        other => anyhow::bail!("未知工具：{other}"),
    };
    Ok(cap_result(&out))
}

fn cap_result(s: &str) -> String {
    if s.chars().count() <= TOOL_RESULT_CAP {
        return s.to_string();
    }
    let cut: String = s.chars().take(TOOL_RESULT_CAP).collect();
    format!("{cut}\n…[结果过长已截断]")
}

/// 从写工具参数里解析受影响的题目 id 列表（用于权限统计与审批摘要）。
fn resolve_affected_ids(name: &str, args: &serde_json::Value) -> Vec<String> {
    if let Some(ids) = args["ids"].as_array() {
        return ids
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
    }
    if let Some(id) = args["id"].as_str() {
        let _ = name;
        return vec![id.to_string()];
    }
    // v0.41.3 待入库题写工具用 key（batch/question_id）定位
    if let Some(key) = args["key"].as_str() {
        let _ = name;
        return vec![key.to_string()];
    }
    Vec::new()
}

/// 审批摘要（一两句话说明这个调用要做什么）。
fn approval_summary(name: &str, args: &serde_json::Value, affected: u32) -> String {
    match name {
        "update_question_meta" => {
            let fields: Vec<String> = args["fields"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            format!("修改 {} 道题的元数据（{}）", affected, fields.join("/"))
        }
        "update_question_body" => "替换 1 道题的正文".to_string(),
        "update_inbox_question_meta" => {
            let fields: Vec<String> = args["fields"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            format!(
                "修改待入库题 {} 的元数据（{}）",
                args["key"].as_str().unwrap_or("?"),
                fields.join("/")
            )
        }
        "update_inbox_question_body" => {
            format!(
                "改写待入库题 {} 的正文",
                args["key"].as_str().unwrap_or("?")
            )
        }
        "rename_question" => format!(
            "把题目 {} 重命名为 {}",
            args["id"].as_str().unwrap_or("?"),
            args["new_id"].as_str().unwrap_or("?")
        ),
        "move_questions" => format!(
            "移动 {} 道题到章节「{}」",
            affected,
            args["chapter"].as_str().unwrap_or("")
        ),
        "delete_questions" => format!("删除 {} 道题（不可撤销，可从 git 历史恢复）", affected),
        "move_question_image" => format!(
            "把题目 {} 的图片 {} 移到 {}",
            args["id"].as_str().unwrap_or("?"),
            args["image"].as_str().unwrap_or("?"),
            args["target_dir"].as_str().unwrap_or("?")
        ),
        "run_python" => "执行 Python 脚本（工作目录 = 题库根目录）".to_string(),
        _ => format!("执行 {}（{} 题）", name, affected),
    }
}

/// 权限门 + 执行一个写工具。返回 (工具结果 JSON, 是否真的发生了写)。
/// 权限不足/被拒绝时返回说明文本且不算写操作。
pub fn execute_write_tool(
    name: &str,
    args: &str,
    vault: &Vault,
    db: &IndexDb,
    hooks: &AgentHooks,
    log: &mut WriteLog,
) -> Result<(String, bool)> {
    if hooks.mode.is_readonly() {
        return Ok((
            "{\"error\": \"当前助手处于只读模式，写工具不可用；请帮用户圈定范围并说明改法即可\"}"
                .to_string(),
            false,
        ));
    }
    if name == "run_python" && !hooks.python_enabled {
        return Ok((
            "{\"error\": \"Python 脚本执行未在设置中开启\"}".to_string(),
            false,
        ));
    }
    let args: serde_json::Value =
        serde_json::from_str(args).with_context(|| format!("工具 {name} 的参数不是合法 JSON"))?;
    let ids = resolve_affected_ids(name, &args);
    let affected = ids.len().max(1) as u32;
    let need_ask = match hooks.mode {
        WriteMode::Yolo => false,
        // 删除与 Python 脚本：无论数量多少都要确认（脚本要经用户审查）
        WriteMode::Ask(th) => affected > th || name == "delete_questions" || name == "run_python",
        WriteMode::ReadOnly => unreachable!(),
    };
    if need_ask {
        // v0.35.0：run_python 审批携带脚本全文供用户审查
        let detail = if name == "run_python" {
            args["script"]
                .as_str()
                .map(|s| s.chars().take(4000).collect())
        } else {
            None
        };
        let req = ApprovalRequest {
            id: APPROVAL_SEQ.fetch_add(1, Ordering::SeqCst),
            tool: name.to_string(),
            summary: approval_summary(name, &args, affected),
            affected,
            sample_ids: ids.iter().take(5).cloned().collect(),
            detail,
        };
        if !(hooks.approve)(req) {
            return Ok((
                "{\"skipped\": \"用户未批准该操作，未执行任何修改\"}".to_string(),
                false,
            ));
        }
    }
    let out = match name {
        "update_question_meta" => {
            let n = tool_update_meta(vault, db, &args)?;
            let fields: Vec<String> = args["fields"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            log.add(n, format!("修改 {} 题的元数据({})", n, fields.join("/")));
            serde_json::to_string(&serde_json::json!({"updated": n}))?
        }
        "update_question_body" => {
            tool_update_body(vault, db, &args)?;
            log.add(1, "改写 1 题正文".to_string());
            serde_json::to_string(&serde_json::json!({"updated": 1}))?
        }
        // v0.41.3 待入库题写工具：写回 inbox 的 question.md，不记 WriteLog——
        // 按 v0.26.3 决策 git 只在确认入库时提交，助手对待入库题的编辑随入库自然入版本历史。
        "update_inbox_question_meta" => {
            let n = tool_update_inbox_meta(vault, db, &args)?;
            serde_json::to_string(&serde_json::json!({"updated": n}))?
        }
        "update_inbox_question_body" => {
            tool_update_inbox_body(vault, &args)?;
            serde_json::to_string(&serde_json::json!({"updated": 1}))?
        }
        "rename_question" => {
            let new_id = tool_rename(vault, db, &args)?;
            log.add(1, format!("重命名 1 题 → {new_id}"));
            serde_json::to_string(&serde_json::json!({"renamed": true, "new_id": new_id}))?
        }
        "move_questions" => {
            let chapter = args["chapter"].as_str().unwrap_or("").to_string();
            let n = chapters::move_questions_to_chapter(vault, &ids, Some(chapter.clone()))?;
            log.add(n, format!("移动 {} 题到「{}」", n, chapter));
            serde_json::to_string(&serde_json::json!({"moved": n}))?
        }
        "delete_questions" => {
            let n = tool_delete(vault, db, &ids)?;
            log.add(n, format!("删除 {} 题", n));
            serde_json::to_string(&serde_json::json!({"deleted": n}))?
        }
        "move_question_image" => {
            let rel = tool_move_image(vault, db, &args)?;
            log.add(1, format!("移动 1 张图片到 {rel}"));
            serde_json::to_string(&serde_json::json!({"moved": true, "to": rel}))?
        }
        "run_python" => {
            let script = args["script"].as_str().context("缺少 script 参数")?;
            let out = tool_run_python(vault, script)?;
            log.add(1, "运行 Python 脚本".to_string());
            out
        }
        other => anyhow::bail!("未知写工具：{other}"),
    };
    if name != "move_questions" {
        // move 工具内部已 scan；其余写操作统一重建索引（Markdown 是真相）
        vault.scan()?;
    }
    (hooks.on_vault_changed)();
    Ok((cap_result(&out), true))
}

// ---------- 写工具实现 ----------

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 题目 id → 绝对路径（questions/ 下）。
fn question_file(vault: &Vault, db: &IndexDb, id: &str) -> Result<(String, PathBuf)> {
    let rec = db
        .get_question(id)?
        .with_context(|| format!("题目不存在：{id}"))?;
    Ok((
        rec.relpath.clone(),
        vault.questions_dir().join(&rec.relpath),
    ))
}

/// update_question_meta：逐题改 frontmatter 字段；chapter 单独走章节移动。
fn tool_update_meta(vault: &Vault, db: &IndexDb, args: &serde_json::Value) -> Result<u32> {
    let ids: Vec<String> = resolve_affected_ids("update_question_meta", args);
    if ids.is_empty() {
        anyhow::bail!("ids 不能为空");
    }
    let fields = &args["fields"];
    if !fields.is_object() {
        anyhow::bail!("fields 必须是对象");
    }
    // chapter 走文件夹搬移（含 frontmatter 改写）
    let mut changed = 0u32;
    if let Some(ch) = fields["chapter"].as_str() {
        changed += chapters::move_questions_to_chapter(vault, &ids, Some(ch.to_string()))?;
    }
    // 其余字段逐题读写
    let mut n = 0u32;
    for id in &ids {
        let (_rel, path) = question_file(vault, db, id)?;
        let text = fs_read(&path)?;
        let mut doc = frontmatter::parse_question(&text)
            .with_context(|| format!("frontmatter 解析失败：{}", path.display()))?;
        if patch_meta_fields(&mut doc, fields)? {
            doc.meta.updated = Some(today());
            std::fs::write(&path, frontmatter::render_question(&doc))?;
            n += 1;
        }
    }
    if n > 0 {
        vault.scan()?;
    }
    Ok(changed + n)
}

/// 把 fields 里的非 chapter 字段（出现才生效）补丁到 doc.meta；返回是否有实际改动。
/// chapter 由调用方各自处理（题库题走文件夹搬移，待入库题走白名单约束）。
fn patch_meta_fields(
    doc: &mut crate::model::QuestionDoc,
    fields: &serde_json::Value,
) -> Result<bool> {
    let mut touched = false;
    if let Some(qt) = fields["qtype"].as_str() {
        if doc.meta.qtype.as_deref() != Some(qt) {
            doc.meta.qtype = Some(qt.to_string());
            touched = true;
        }
    }
    if fields.get("difficulty").is_some() {
        match fields["difficulty"].as_i64() {
            Some(d) => {
                let d = d as i32;
                if !(1..=5).contains(&d) {
                    anyhow::bail!("难度必须在 1-5 之间");
                }
                if doc.meta.difficulty != Some(d) {
                    doc.meta.difficulty = Some(d);
                    touched = true;
                }
            }
            None => {
                if doc.meta.difficulty.is_some() {
                    doc.meta.difficulty = None;
                    touched = true;
                }
            }
        }
    }
    if fields.get("source").is_some() {
        match fields["source"].as_str() {
            Some(s) if !s.is_empty() => {
                if doc.meta.source.as_deref() != Some(s) {
                    doc.meta.source = Some(s.to_string());
                    touched = true;
                }
            }
            _ => {
                if doc.meta.source.is_some() {
                    doc.meta.source = None;
                    touched = true;
                }
            }
        }
    }
    if fields.get("source_detail").is_some() {
        match fields["source_detail"].as_str() {
            Some(s) => {
                if doc.meta.source_detail.as_deref() != Some(s) {
                    doc.meta.source_detail = Some(s.to_string());
                    touched = true;
                }
            }
            None => {
                if doc.meta.source_detail.is_some() {
                    doc.meta.source_detail = None;
                    touched = true;
                }
            }
        }
    }
    if let Some(kw) = fields["keywords"].as_array() {
        let kw: Vec<String> = kw
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        if doc.meta.keywords != kw {
            doc.meta.keywords = kw;
            touched = true;
        }
    }
    if let Some(kn) = fields["knowledge"].as_array() {
        let kn: Vec<String> = kn
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        if doc.meta.knowledge != kn {
            doc.meta.knowledge = kn;
            touched = true;
        }
    }
    if fields.get("score").is_some() {
        match fields["score"].as_f64() {
            Some(s) if s >= 0.0 => {
                if doc.meta.score != Some(s) {
                    doc.meta.score = Some(s);
                    touched = true;
                }
            }
            _ => {
                if doc.meta.score.is_some() {
                    doc.meta.score = None;
                    touched = true;
                }
            }
        }
    }
    Ok(touched)
}

fn fs_read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("读取失败：{}", path.display()))
}

/// update_question_body：整体替换正文。
fn tool_update_body(vault: &Vault, db: &IndexDb, args: &serde_json::Value) -> Result<()> {
    let id = args["id"].as_str().context("缺少 id 参数")?;
    let body = args["body"].as_str().context("缺少 body 参数")?;
    let (_rel, path) = question_file(vault, db, id)?;
    let text = fs_read(&path)?;
    let mut doc = frontmatter::parse_question(&text)
        .with_context(|| format!("frontmatter 解析失败：{}", path.display()))?;
    if body.trim().is_empty() {
        anyhow::bail!("新正文不能为空");
    }
    doc.body = body.to_string();
    doc.meta.updated = Some(today());
    std::fs::write(&path, frontmatter::render_question(&doc))?;
    Ok(())
}

/// 正文是否含「## 答案」小节（整行匹配，与前端 stemOf 同语义）。
fn has_answer_section(body: &str) -> bool {
    body.lines().any(|l| l.trim() == "## 答案")
}

/// v0.41.3 解析并校验待入库题 key（"batch/question_id"），返回题目目录（含存在性检查）。
fn inbox_question_dir(vault: &Vault, key: &str) -> Result<PathBuf> {
    let (batch, qid) = key
        .split_once('/')
        .with_context(|| format!("key「{key}」必须是 batch/question_id 格式"))?;
    if batch.is_empty()
        || qid.is_empty()
        || batch.contains('/')
        || qid.contains('/')
        || key.contains("..")
        || key.contains('\\')
    {
        anyhow::bail!("key「{key}」不合法：必须是 batch/question_id，不含路径分隔符与 ..");
    }
    let dir = vault.inbox_dir().join(batch).join(format!("q_{qid}"));
    if !dir.join("question.md").is_file() {
        anyhow::bail!("该题已不在待入库队列（可能已入库或删除）：{key}");
    }
    Ok(dir)
}

/// v0.41.3 update_inbox_question_meta：改待入库题的 frontmatter。
/// chapter 走导入管线同款白名单约束（constrain_chapter），不允许助手发明新章节；
/// 写回用题库同款 render_question，保证格式约定不破。
fn tool_update_inbox_meta(vault: &Vault, db: &IndexDb, args: &serde_json::Value) -> Result<u32> {
    let key = args["key"].as_str().context("缺少 key 参数")?;
    let fields = &args["fields"];
    if !fields.is_object() {
        anyhow::bail!("fields 必须是对象");
    }
    let dir = inbox_question_dir(vault, key)?;
    let path = dir.join("question.md");
    let text = fs_read(&path)?;
    let mut doc = frontmatter::parse_question(&text)
        .with_context(|| format!("frontmatter 解析失败：{}", path.display()))?;
    let mut touched = false;
    if let Some(ch) = fields["chapter"].as_str() {
        let allowed: Vec<String> = db.chapters()?.iter().map(|c| c.chapter.clone()).collect();
        let new_ch = crate::pipeline::constrain_chapter(Some(ch.to_string()), Some(&allowed));
        if doc.meta.chapter != new_ch {
            doc.meta.chapter = new_ch;
            touched = true;
        }
    }
    if patch_meta_fields(&mut doc, fields)? {
        touched = true;
    }
    if touched {
        doc.meta.updated = Some(today());
        std::fs::write(&path, frontmatter::render_question(&doc))?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// v0.41.3 update_inbox_question_body：整体替换待入库题正文（frontmatter 不动）。
/// 忠实性红线（v0.24.0 决策同款）：原题有「## 答案」小节则新正文必须保留——
/// 可以修订答案内容，但不能整节丢弃；原题无答案的不得虚构新增。
fn tool_update_inbox_body(vault: &Vault, args: &serde_json::Value) -> Result<()> {
    let key = args["key"].as_str().context("缺少 key 参数")?;
    let body = args["body"].as_str().context("缺少 body 参数")?;
    if body.trim().is_empty() {
        anyhow::bail!("新正文不能为空");
    }
    let dir = inbox_question_dir(vault, key)?;
    let path = dir.join("question.md");
    let text = fs_read(&path)?;
    let mut doc = frontmatter::parse_question(&text)
        .with_context(|| format!("frontmatter 解析失败：{}", path.display()))?;
    if has_answer_section(&doc.body) && !has_answer_section(body) {
        anyhow::bail!(
            "新正文缺少「## 答案」小节：原题有答案，必须保留（可修订内容，不能整节丢弃）"
        );
    }
    doc.body = body.to_string();
    doc.meta.updated = Some(today());
    std::fs::write(&path, frontmatter::render_question(&doc))?;
    Ok(())
}

/// rename_question：题目目录名即 id，重命名 = 改文件夹 + meta.id。
fn tool_rename(vault: &Vault, db: &IndexDb, args: &serde_json::Value) -> Result<String> {
    let id = args["id"].as_str().context("缺少 id 参数")?;
    let new_id = args["new_id"].as_str().context("缺少 new_id 参数")?.trim();
    if new_id.is_empty()
        || new_id.len() > 64
        || new_id.contains('/')
        || new_id.contains('\\')
        || new_id.contains("..")
        || !new_id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == ' ')
    {
        anyhow::bail!(
            "新 id「{new_id}」不合法：只能含中英文、数字、空格、-、_，最长 64 字符，不含路径分隔符"
        );
    }
    if db.get_question(new_id)?.is_some() {
        anyhow::bail!("id「{new_id}」已存在，不能重命名");
    }
    let (_rel, path) = question_file(vault, db, id)?;
    let dir = path
        .parent()
        .with_context(|| format!("题目路径缺少目录层级：{}", path.display()))?
        .to_path_buf();
    let new_dir = dir.with_file_name(new_id);
    if new_dir.exists() {
        anyhow::bail!("目标目录已存在：{}", new_dir.display());
    }
    std::fs::rename(&dir, &new_dir)?;
    let text = fs_read(&new_dir.join("question.md"))?;
    let mut doc = frontmatter::parse_question(&text)?;
    doc.meta.id = new_id.to_string();
    doc.meta.updated = Some(today());
    std::fs::write(
        new_dir.join("question.md"),
        frontmatter::render_question(&doc),
    )?;
    Ok(new_id.to_string())
}

/// delete_questions：整目录删除（truth 侧）；scan 由调用方统一做。
fn tool_delete(vault: &Vault, db: &IndexDb, ids: &[String]) -> Result<u32> {
    let mut n = 0u32;
    for id in ids {
        let (_rel, path) = match question_file(vault, db, id) {
            Ok(v) => v,
            Err(_) => continue, // 已不存在则跳过
        };
        if let Some(dir) = path.parent() {
            std::fs::remove_dir_all(dir)?;
            n += 1;
        }
    }
    Ok(n)
}

/// move_question_image：把图片移到题库内固定文件夹，并改写正文引用。
fn tool_move_image(vault: &Vault, db: &IndexDb, args: &serde_json::Value) -> Result<String> {
    let id = args["id"].as_str().context("缺少 id 参数")?;
    let image = args["image"].as_str().context("缺少 image 参数")?;
    let target_dir = args["target_dir"]
        .as_str()
        .context("缺少 target_dir 参数")?;
    if target_dir.starts_with('/') || target_dir.contains("..") || target_dir.is_empty() {
        anyhow::bail!("目标文件夹不合法：必须是题库根目录下的相对路径，如 assets/images");
    }
    let (_rel, path) = question_file(vault, db, id)?;
    let dir = path
        .parent()
        .with_context(|| format!("题目路径缺少目录层级：{}", path.display()))?
        .to_path_buf();
    let src = dir.join(image);
    if !src.is_file() {
        anyhow::bail!("图片不存在：{}", src.display());
    }
    let dst_dir = vault.root.join(target_dir);
    std::fs::create_dir_all(&dst_dir)?;
    let dst = dst_dir.join(image);
    if dst.exists() {
        anyhow::bail!("目标位置已有同名文件：{}", dst.display());
    }
    std::fs::rename(&src, &dst)?;
    // 改写正文引用：](image) → ](相对路径)
    let rel = relative_path(&dir, &dst);
    let text = fs_read(&path)?;
    let mut doc = frontmatter::parse_question(&text)?;
    let old_ref = format!("]({image})");
    if doc.body.contains(&old_ref) {
        doc.body = doc.body.replace(&old_ref, &format!("]({rel})"));
        doc.meta.updated = Some(today());
        std::fs::write(&path, frontmatter::render_question(&doc))?;
    }
    Ok(format!("{target_dir}/{image}"))
}

/// v0.35.0 run_python：在题库根目录下用 python3 执行脚本（60 秒超时）。
/// 返回 JSON：exit_code / stdout / stderr（输出各自截断，总长度由 cap_result 兜底）。
fn tool_run_python(vault: &Vault, script: &str) -> Result<String> {
    if script.trim().is_empty() {
        anyhow::bail!("脚本不能为空");
    }
    if script.len() > 50_000 {
        anyhow::bail!("脚本过长（>50KB）");
    }
    // 临时脚本名必须每次唯一：同一进程内多个工具调用/测试并行时会互相覆盖
    let uniq = APPROVAL_SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp =
        std::env::temp_dir().join(format!("qv-agent-{}-{uniq}-{nanos}.py", std::process::id()));
    std::fs::write(&tmp, script).context("写入临时脚本失败")?;
    let mut child = std::process::Command::new("python3")
        .arg(&tmp)
        .current_dir(&vault.root)
        .env("PYTHONUNBUFFERED", "1")
        .env("VAULT_ROOT", &vault.root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("启动 python3 失败：请确认系统已安装 Python 3")?;
    let start = std::time::Instant::now();
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(_status)) => break child.wait_with_output().context("读取脚本输出失败"),
            Ok(None) => {
                if start.elapsed() > std::time::Duration::from_secs(60) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&tmp);
                    anyhow::bail!("脚本执行超时（超过 60 秒），已强制终止");
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e).context("等待脚本结束失败");
            }
        }
    };
    let _ = std::fs::remove_file(&tmp);
    let output = outcome?;
    let cap = |v: &[u8]| -> String { String::from_utf8_lossy(v).chars().take(4000).collect() };
    Ok(serde_json::to_string(&serde_json::json!({
        "exit_code": output.status.code().unwrap_or(-1),
        "stdout": cap(&output.stdout),
        "stderr": cap(&output.stderr),
    }))?)
}

/// 计算 from_dir → to 的相对路径（以 / 分隔，供 Markdown 图片引用）。
fn relative_path(from_dir: &Path, to: &Path) -> String {
    let from: Vec<_> = from_dir.components().collect();
    let to_c: Vec<_> = to.components().collect();
    let mut i = 0;
    while i < from.len() && i < to_c.len() && from[i] == to_c[i] {
        i += 1;
    }
    let mut parts: Vec<String> = vec!["..".to_string(); from.len() - i];
    for c in &to_c[i..] {
        parts.push(c.as_os_str().to_string_lossy().to_string());
    }
    parts.join("/")
}

// ---------- 只读工具实现 ----------

fn tool_vault_overview(vault: &Vault, _db: &IndexDb) -> Result<String> {
    let stats = vault.stats()?;
    // 章节按一级目录聚合：完整路径清单在大题库下会超工具结果上限被截断，
    // 导致模型只看到部分章节而误报总数；聚合后既 compact 又保留正确分布。
    let mut top: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for c in &stats.chapters {
        let root = c.chapter.split('/').next().unwrap_or(&c.chapter).to_string();
        *top.entry(root).or_insert(0) += c.count as u64;
    }
    let chapters: Vec<serde_json::Value> = top
        .iter()
        .map(|(k, v)| serde_json::json!({"chapter": k, "count": v}))
        .collect();
    Ok(serde_json::to_string(&serde_json::json!({
        "question_count": stats.question_count,
        "inbox_pending": stats.inbox_count,
        "exam_count": stats.exam_count,
        "chapters_top_level": chapters,
        "chapter_path_count": stats.chapters.len(),
        "qtypes": stats.qtypes,
        "sources": stats.sources.iter().map(|s| serde_json::json!({
            "source": s.source, "count": s.count,
        })).collect::<Vec<_>>(),
    }))?)
}

fn tool_list_chapters(db: &IndexDb) -> Result<String> {
    let chapters = db.chapters()?;
    Ok(serde_json::to_string(
        &chapters
            .iter()
            .map(|c| serde_json::json!({"chapter": c.chapter, "count": c.count}))
            .collect::<Vec<_>>(),
    )?)
}

fn tool_search(args: &serde_json::Value, db: &IndexDb) -> Result<String> {
    let query = args["query"].as_str().unwrap_or("");
    let chapter = args["chapter"].as_str().filter(|s| !s.is_empty());
    let limit = args["limit"].as_u64().unwrap_or(10).clamp(1, 30) as u32;
    let filter = SearchFilter {
        chapters: chapter.map(|c| vec![c.to_string()]).unwrap_or_default(),
        limit: Some(limit),
        ..Default::default()
    };
    let hits = db.search(query, &filter)?;
    let rows: Vec<serde_json::Value> = hits
        .iter()
        .map(|q| {
            serde_json::json!({
                "id": q.id,
                "chapter": q.chapter,
                "qtype": q.qtype,
                "difficulty": q.difficulty,
                "source": q.source,
                "snippet": q.snippet.chars().take(160).collect::<String>(),
            })
        })
        .collect();
    Ok(serde_json::to_string(&serde_json::json!({
        "total_returned": rows.len(),
        "questions": rows,
    }))?)
}

fn tool_get_question(args: &serde_json::Value, db: &IndexDb) -> Result<String> {
    let id = args["id"].as_str().context("缺少 id 参数")?;
    let rec = db
        .get_question(id)?
        .with_context(|| format!("题目不存在：{id}"))?;
    Ok(serde_json::to_string(&serde_json::json!({
        "relpath": rec.relpath,
        "meta": rec.doc.meta,
        "body": rec.doc.body,
    }))?)
}

fn tool_list_images(vault: &Vault, args: &serde_json::Value, db: &IndexDb) -> Result<String> {
    let id = args["id"].as_str().context("缺少 id 参数")?;
    let rec = db
        .get_question(id)?
        .with_context(|| format!("题目不存在：{id}"))?;
    let dir = vault.questions_dir().join(&rec.relpath);
    let dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or(dir);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .with_context(|| format!("读取题目目录失败：{}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let ext = n.rsplit('.').next().unwrap_or("");
            matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
        })
        .collect();
    names.sort();
    Ok(serde_json::to_string(&serde_json::json!({
        "id": id,
        "images": names,
        "has_images": !names.is_empty(),
    }))?)
}

/// 助手一轮对话：把用户消息加入会话 → agent 循环（流式 + 只读工具 + 受权限门约束的写工具）
/// → git 记录 → 推送事件。
///
/// - `messages` 为会话历史（含系统提示），函数会就地追加；
/// - `emit` 在后台线程调用，把增量/工具/审批/完成/错误推给前端；
/// - `cancel` 在轮次之间检查（阻塞式 HTTP 无法中途打断当前请求）；
/// - 返回本轮写操作统计；git 提交按 hooks 的设置在本函数末尾完成。
pub fn run_turn(
    client: &LlmClient,
    model: &str,
    vault: &Vault,
    index_path: &std::path::Path,
    messages: &mut Vec<Message>,
    user_text: &str,
    cancel: &Arc<AtomicBool>,
    hooks: &AgentHooks,
    emit: &dyn Fn(AgentEvent),
) -> Result<TurnOutcome> {
    messages.push(Message::text("user", user_text));
    let mut db = IndexDb::open(index_path).context("打开题库索引失败")?;
    let tools = tool_schemas(&hooks.mode, hooks.python_enabled);
    let mut write_log = WriteLog::default();
    let mut last_call: Option<(String, String)> = None;
    let mut repeat: usize = 0;

    for _round in 0..MAX_TOOL_ROUNDS {
        if cancel.load(Ordering::SeqCst) {
            anyhow::bail!("已取消");
        }
        let mut streamed_text = String::new();
        let reply = client.chat_stream(model, messages, Some(&tools), &mut |delta| {
            streamed_text.push_str(delta);
            let mut e = ev("delta");
            e.text = Some(delta.to_string());
            emit(e);
        })?;

        match reply.tool_calls {
            None => {
                // 最终回答：正文已流式推送
                messages.push(Message {
                    role: "assistant".into(),
                    content: serde_json::Value::String(reply.content),
                    tool_calls: None,
                    tool_call_id: None,
                });
                // 本轮有写操作 → 按设置自动/询问后 git 提交（Markdown 真相已落盘、索引已重建）
                let mut git_short = None;
                // iOS 不编译 git 模块（iPad 版 v1 无版本历史），写操作照常落盘，仅不自动提交
                #[cfg(not(target_os = "ios"))]
                if write_log.changed > 0 {
                    let summary = write_log.summary();
                    let do_commit = hooks.git_auto_commit
                        || (hooks.ask_git_commit)(GitAsk {
                            changed: write_log.changed,
                            summary: summary.clone(),
                        });
                    if do_commit {
                        git_short = git::commit_all(&vault.root, &format!("助手：{summary}"))
                            .ok()
                            .flatten();
                    }
                }
                emit(ev("done"));
                trim_context(messages);
                return Ok(TurnOutcome {
                    changed: write_log.changed,
                    summary: write_log.summary(),
                    git_short,
                });
            }
            Some(calls) => {
                // 工具轮：正文（若有）作为叙述一并入历史
                messages.push(serde_json::from_value::<Message>(serde_json::json!({
                    "role": "assistant",
                    "content": reply.content,
                    "tool_calls": calls,
                }))?);
                for call in &calls {
                    let name = call["function"]["name"].as_str().unwrap_or("").to_string();
                    let args = call["function"]["arguments"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    // v0.35.4 真正的循环检测：同（工具+参数）连续重复 ≥3 次才判死循环，
                    // 而不是数轮数——分批批量处理调用次数多但每次都是不同的正当操作。
                    if track_repeat(&mut last_call, &mut repeat, &name, &args) >= LOOP_REPEAT_LIMIT
                    {
                        anyhow::bail!(
                            "检测到模型反复执行同一操作（{name}，参数相同，已连续 {LOOP_REPEAT_LIMIT} 次），\
                             已停止以避免死循环。若是误判，请补充说明后重发；也可以点「清空对话」重置会话"
                        );
                    }
                    let mut e = ev("tool");
                    e.tool = Some(name.clone());
                    e.tool_args = Some(args.chars().take(200).collect());
                    emit(e);
                    let result = if WRITE_TOOLS.contains(&name.as_str()) {
                        match execute_write_tool(&name, &args, vault, &db, hooks, &mut write_log) {
                            Ok((out, wrote)) => {
                                if wrote {
                                    // 写后索引已重建：重开连接，后续工具读到最新真相
                                    db = IndexDb::open(index_path)
                                        .context("写操作后重开索引失败")?;
                                }
                                out
                            }
                            Err(err) => format!("{{\"error\": \"{err}\"}}"),
                        }
                    } else {
                        execute_tool(&name, &args, vault, &db)
                            .unwrap_or_else(|err| format!("{{\"error\": \"{err}\"}}"))
                    };
                    // OpenAI 协议要求 tool 消息带其应答的 tool_call id（DeepSeek 422 修复）
                    messages.push(Message::tool(
                        call["id"].as_str().map(|s| s.to_string()),
                        result,
                    ));
                }
            }
        }
    }
    anyhow::bail!(
        "工具调用轮数达到安全上限（{MAX_TOOL_ROUNDS} 轮），已停止。\
         若是大批量任务，建议拆成几轮对话分段处理；若模型疑似循环，请清空对话后重试"
    )
}

/// 上下文裁剪：保留系统提示 + 最近 MAX_CONTEXT_MESSAGES 条，防长会话爆 token。
fn trim_context(messages: &mut Vec<Message>) {
    if messages.len() <= MAX_CONTEXT_MESSAGES + 1 {
        return;
    }
    let system: Vec<Message> = messages
        .iter()
        .take(1)
        .filter(|m| m.role == "system")
        .cloned()
        .collect();
    let keep = messages.len() - MAX_CONTEXT_MESSAGES;
    let mut rest: Vec<Message> = messages.split_off(keep);
    // 裁剪点可能正好切在一个「assistant 发起工具调用 → 工具返回结果」的消息组中间。
    // 若保留窗口以孤儿 tool 消息开头（其应答的 assistant 已被裁掉），DeepSeek/OpenAI
    // 会直接 400：Messages with role 'tool' must be a response to a preceding
    // message with 'tool_calls'。同样，尾部若剩 assistant(tool_calls) 而其 tool
    // 回复被裁掉也要丢弃，否则同样 400（v0.35.2 修复）。
    let mut start = 0;
    while start < rest.len() && rest[start].role == "tool" {
        start += 1;
    }
    rest.drain(..start);
    while let Some(last) = rest.last() {
        if last.role == "assistant" && last.tool_calls.is_some() {
            rest.pop();
        } else {
            break;
        }
    }
    messages.clear();
    messages.extend(system);
    messages.append(&mut rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_are_valid_openai_tools() {
        for mode in [WriteMode::ReadOnly, WriteMode::Ask(5), WriteMode::Yolo] {
            let tools = tool_schemas(&mode, false);
            let arr = tools.as_array().unwrap();
            assert!(arr.len() >= 5, "至少提供 5 个只读工具");
            for t in arr {
                assert_eq!(t["type"], "function");
                assert!(t["function"]["name"].as_str().unwrap().len() > 1);
                assert_eq!(t["function"]["parameters"]["type"], "object");
            }
            let has_write = arr
                .iter()
                .any(|t| t["function"]["name"].as_str().unwrap() == "delete_questions");
            assert_eq!(
                has_write,
                !mode.is_readonly(),
                "readonly 模式不应开放写工具"
            );
        }
        // v0.35.0：run_python 仅 python_enabled 时开放
        let off = tool_schemas(&WriteMode::Ask(5), false);
        assert!(off
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["function"]["name"].as_str().unwrap() != "run_python"));
        let on = tool_schemas(&WriteMode::Ask(5), true);
        assert!(on
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"].as_str().unwrap() == "run_python"));
    }

    #[test]
    fn write_mode_from_config_defaults() {
        assert!(matches!(
            WriteMode::from_config(None, None),
            WriteMode::Ask(5)
        ));
        assert!(matches!(
            WriteMode::from_config(Some("ask"), Some(10)),
            WriteMode::Ask(10)
        ));
        assert!(matches!(
            WriteMode::from_config(Some("yolo"), None),
            WriteMode::Yolo
        ));
        assert!(matches!(
            WriteMode::from_config(Some("readonly"), None),
            WriteMode::ReadOnly
        ));
        // 阈值最小为 1，0 视为 1
        assert!(matches!(
            WriteMode::from_config(Some("ask"), Some(0)),
            WriteMode::Ask(1)
        ));
    }

    #[test]
    fn resolve_affected_ids_from_array_or_single() {
        let v: serde_json::Value = serde_json::json!({"ids": ["a", "b", "c"]});
        assert_eq!(
            resolve_affected_ids("move_questions", &v),
            vec!["a", "b", "c"]
        );
        let v: serde_json::Value = serde_json::json!({"id": "x"});
        assert_eq!(resolve_affected_ids("update_question_body", &v), vec!["x"]);
        let v: serde_json::Value = serde_json::json!({});
        assert!(resolve_affected_ids("move_questions", &v).is_empty());
    }

    #[test]
    fn approval_summary_mentions_delete_count() {
        let v: serde_json::Value = serde_json::json!({"ids": ["a", "b"]});
        let s = approval_summary("delete_questions", &v, 2);
        assert!(s.contains("删除 2 道题"));
    }

    #[test]
    fn relative_path_computed_correctly() {
        let from = Path::new("/vault/questions/ch1/q1");
        let to = Path::new("/vault/assets/images/pic.png");
        assert_eq!(relative_path(from, to), "../../../assets/images/pic.png");
        let to2 = Path::new("/vault/questions/ch1/q1/pic.png");
        assert_eq!(relative_path(from, to2), "pic.png");
    }

    /// v0.34.0 写工具集成测试：临时 vault + 假钩子。
    fn test_vault() -> (tempfile::TempDir, Vault) {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(&tmp.path().join("vault")).unwrap();
        let mk = |id: &str, chapter: &str, meta: &str, body: &str| {
            let qdir = v.questions_dir().join(chapter).join(id);
            std::fs::create_dir_all(&qdir).unwrap();
            std::fs::write(
                qdir.join("question.md"),
                format!("---\nid: {id}\nchapter: {chapter}\n{meta}---\n\n{body}"),
            )
            .unwrap();
        };
        mk(
            "q1",
            "极限",
            "type: 计算题\ndifficulty: 2\n",
            "求极限。\n\n![图](pic1.png)\n\n## 答案\n\n0。",
        );
        mk("q2", "极限", "", "求导数。");
        mk("q3", "微分", "", "求积分。");
        let _ = std::fs::write(
            v.questions_dir().join("极限").join("q1").join("pic1.png"),
            b"fake-png",
        );
        v.scan().unwrap();
        (tmp, v)
    }

    fn no_hooks(mode: WriteMode) -> AgentHooks<'static> {
        AgentHooks {
            mode,
            approve: &|_| true,
            ask_git_commit: &|_| true,
            git_auto_commit: false,
            python_enabled: true,
            on_vault_changed: &|| {},
        }
    }

    #[test]
    fn write_meta_body_rename_move_delete_and_image() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        let mut log = WriteLog::default();

        // 元数据批量修改（knowledge 替换 + 难度清除 + 分值设置）
        let args = r#"{"ids":["q1","q2"],"fields":{"knowledge":["极限","单调有界"],"difficulty":null,"score":5}}"#;
        let (out, wrote) = execute_write_tool(
            "update_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote && out.contains("\"updated\":2"));
        let d1 = db.get_question("q1").unwrap().unwrap().doc;
        assert_eq!(d1.meta.knowledge, vec!["极限", "单调有界"]);
        assert_eq!(d1.meta.difficulty, None);
        assert_eq!(d1.meta.score, Some(5.0));

        // 正文替换
        let args = r#"{"id":"q2","body":"求二阶导数。\n\n## 答案\n\n1。"}"#;
        let (_out, wrote) = execute_write_tool(
            "update_question_body",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote);
        let d2 = std::fs::read_to_string(v.questions_dir().join("极限/q2/question.md")).unwrap();
        assert!(d2.contains("求二阶导数。"));

        // 重命名（目录名即 id）
        let args = r#"{"id":"q2","new_id":"q2-renamed"}"#;
        let (_out, wrote) = execute_write_tool(
            "rename_question",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote);
        assert!(v
            .questions_dir()
            .join("极限/q2-renamed/question.md")
            .exists());
        assert!(!v.questions_dir().join("极限/q2").exists());
        // 索引已重建：新 id 可查，旧 id 消失
        assert!(db.get_question("q2-renamed").unwrap().is_some());

        // 章节移动（跨章节）
        let args = r#"{"ids":["q3"],"chapter":"积分/不定积分"}"#;
        let (out, wrote) = execute_write_tool(
            "move_questions",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote && out.contains("\"moved\":1"));
        // 章节目录扁平存储：层级「/」在文件夹名中转「-」（与导入管线 safe_chapter 一致）
        assert!(v
            .questions_dir()
            .join("积分-不定积分/q3/question.md")
            .exists());

        // 图片移动：文件移位 + 正文引用改写
        let args = r#"{"id":"q1","image":"pic1.png","target_dir":"assets/images"}"#;
        let (_out, wrote) = execute_write_tool(
            "move_question_image",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote);
        assert!(v.root.join("assets/images/pic1.png").exists());
        let d1text =
            std::fs::read_to_string(v.questions_dir().join("极限/q1/question.md")).unwrap();
        assert!(d1text.contains("](../../../assets/images/pic1.png)"));

        // 删除
        let args = r#"{"ids":["q3"]}"#;
        let (out, wrote) = execute_write_tool(
            "delete_questions",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote && out.contains("\"deleted\":1"));
        assert!(!v.questions_dir().join("积分-不定积分/q3").exists());
        assert!(db.get_question("q3").unwrap().is_none());
        assert_eq!(log.changed, 7);
    }

    #[test]
    fn permission_gate_asks_over_threshold_and_always_for_delete() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();

        // ask(5)：6 题 > 5 → 需要审批；拒绝则不执行
        let asked = std::cell::Cell::new(0);
        let deny = AgentHooks {
            mode: WriteMode::Ask(5),
            approve: &|req| {
                asked.set(asked.get() + 1);
                assert_eq!(req.affected, 6);
                false // 用户拒绝
            },
            ask_git_commit: &|_| true,
            git_auto_commit: false,
            python_enabled: true,
            on_vault_changed: &|| {},
        };
        // 造 6 个题
        for i in 0..6 {
            let qdir = v.questions_dir().join("批量").join(format!("b{i}"));
            std::fs::create_dir_all(&qdir).unwrap();
            std::fs::write(
                qdir.join("question.md"),
                format!("---\nid: b{i}\nchapter: 批量\n---\n\n题 {i}。"),
            )
            .unwrap();
        }
        v.scan().unwrap();
        let ids: Vec<String> = (0..6).map(|i| format!("b{i}")).collect();
        let args = serde_json::json!({"ids": ids, "chapter": "新章节"}).to_string();
        let mut log = WriteLog::default();
        let (out, wrote) =
            execute_write_tool("move_questions", &args, &v, &db, &deny, &mut log).unwrap();
        assert!(!wrote && out.contains("未批准"));
        assert_eq!(asked.get(), 1);
        assert!(v.questions_dir().join("批量/b0").exists());

        // 删除：ask 模式下即使 1 题也要审批；批准才执行
        let asked = std::cell::Cell::new(0);
        let allow = AgentHooks {
            mode: WriteMode::Ask(5),
            approve: &|req| {
                asked.set(asked.get() + 1);
                assert_eq!(req.tool, "delete_questions");
                true
            },
            ask_git_commit: &|_| true,
            git_auto_commit: false,
            python_enabled: true,
            on_vault_changed: &|| {},
        };
        let args = r#"{"ids":["q1"]}"#;
        let (_out, wrote) =
            execute_write_tool("delete_questions", args, &v, &db, &allow, &mut log).unwrap();
        assert!(wrote && asked.get() == 1);

        // readonly：写工具直接拒绝，不执行
        let (_out, wrote) = execute_write_tool(
            "delete_questions",
            r#"{"ids":["q2"]}"#,
            &v,
            &db,
            &no_hooks(WriteMode::ReadOnly),
            &mut log,
        )
        .unwrap();
        assert!(!wrote && v.questions_dir().join("极限/q2").exists());
    }

    #[test]
    fn run_python_executes_with_vault_env_and_caps() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        let mut log = WriteLog::default();
        let script = r#"import os, json
print("VAULT_ROOT=" + os.environ["VAULT_ROOT"])
print("CWD_OK=" + str(os.getcwd() == os.environ["VAULT_ROOT"]).lower())
print(json.dumps({"questions": sorted(os.listdir("questions"))}))"#;
        let args = serde_json::json!({"script": script}).to_string();
        let (out, wrote) = execute_write_tool(
            "run_python",
            &args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote);
        assert!(out.contains("\"exit_code\":0"), "out={out}");
        assert!(out.contains("VAULT_ROOT="));
        assert!(out.contains("CWD_OK=true"));
        assert!(out.contains("questions"));
        assert_eq!(log.changed, 1);

        // 非零退出码如实返回
        let args = serde_json::json!({"script": "import sys; sys.exit(3)"}).to_string();
        let (out, _) = execute_write_tool(
            "run_python",
            &args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(out.contains("\"exit_code\":3"));

        // python_enabled=false：直接拒绝
        let deny = AgentHooks {
            python_enabled: false,
            ..no_hooks(WriteMode::Yolo)
        };
        let args = serde_json::json!({"script": "print(1)"}).to_string();
        let (out, wrote) =
            execute_write_tool("run_python", &args, &v, &db, &deny, &mut log).unwrap();
        assert!(!wrote && out.contains("未在设置中开启"));
    }

    #[test]
    #[cfg(unix)]
    fn run_python_timeout_kills_long_script() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        let mut log = WriteLog::default();
        let args = serde_json::json!({"script": "import time; time.sleep(90)"}).to_string();
        let t0 = std::time::Instant::now();
        let res = execute_write_tool(
            "run_python",
            &args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        );
        // 超时路径：Err 含「超时」；CI 无 python3 时则是启动失败——两者都算通过（关键是不挂 90 秒）
        match res {
            Ok(_) => assert!(
                t0.elapsed() < std::time::Duration::from_secs(75),
                "应被 60s 超时终止"
            ),
            Err(e) => {
                let msg = format!("{e:#}");
                assert!(
                    msg.contains("超时") || msg.contains("python3"),
                    "意外错误：{msg}"
                );
            }
        }
    }

    #[test]
    fn run_python_ask_mode_always_requests_approval_with_script_detail() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        let seen = std::cell::RefCell::new(None::<ApprovalRequest>);
        let allow = AgentHooks {
            mode: WriteMode::Ask(100), // 阈值很大也要问
            approve: &|req| {
                *seen.borrow_mut() = Some(req.clone());
                true
            },
            ask_git_commit: &|_| true,
            git_auto_commit: false,
            python_enabled: true,
            on_vault_changed: &|| {},
        };
        let mut log = WriteLog::default();
        let args = serde_json::json!({"script": "print('hi')"}).to_string();
        let (_out, wrote) =
            execute_write_tool("run_python", &args, &v, &db, &allow, &mut log).unwrap();
        assert!(wrote);
        let req = seen.borrow().clone().unwrap();
        assert_eq!(req.tool, "run_python");
        assert_eq!(req.detail.as_deref(), Some("print('hi')"));
    }

    #[test]
    fn cap_result_truncates_and_marks() {
        let short = "短结果".repeat(10);
        assert_eq!(cap_result(&short), short);
        let long = "长".repeat(TOOL_RESULT_CAP + 100);
        let capped = cap_result(&long);
        assert!(capped.contains("已截断"));
        assert!(capped.chars().count() < TOOL_RESULT_CAP + 20);
    }

    #[test]
    fn track_repeat_detects_only_identical_consecutive_calls() {
        let mut last = None;
        let mut repeat = 0;
        // 同调用连续 3 次 → 判循环
        assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=1"), 1);
        assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=1"), 2);
        assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=1"), 3);
        // 换参数归零
        assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=2"), 1);
        // 换工具归零
        assert_eq!(
            track_repeat(&mut last, &mut repeat, "search_questions", "a=2"),
            1
        );
        // 交替调用永远达不到循环阈值
        for _ in 0..10 {
            assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=1"), 1);
            assert_eq!(track_repeat(&mut last, &mut repeat, "run_python", "a=2"), 1);
        }
    }

    #[test]
    fn selection_context_lists_selected_questions() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        let ids = vec!["q1".to_string(), "q2".to_string(), "q3".to_string()];
        let ctx = build_selection_context(&ids, &db).unwrap();
        assert!(ctx.contains("【界面选中】"));
        assert!(ctx.contains("勾选了 3 道题"));
        // 每题一行：完整 id + 章节 + 题型
        assert!(ctx.contains("q1 | 极限 | 计算题 | 难度2"));
        assert!(ctx.contains("q2 | 极限"));
        assert!(ctx.contains("q3 | 微分"));
        // 完整 id 列表按勾选顺序
        let list_pos = ctx.find("完整 id 列表").unwrap();
        let tail = &ctx[list_pos..];
        assert!(tail.contains("q1, q2, q3"));
    }

    #[test]
    fn selection_context_skips_missing_and_dedupes() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        // q2 重复 + qX 不存在
        let ids = vec![
            "q2".to_string(),
            "q1".to_string(),
            "q2".to_string(),
            "qX".to_string(),
        ];
        let ctx = build_selection_context(&ids, &db).unwrap();
        assert!(
            ctx.contains("勾选了 3 道题"),
            "去重后 3 个 id（qX 仍计数但被标记缺失）"
        );
        assert!(ctx.contains("未在索引中找到"), "缺失 id 要有说明");
        // 顺序保持勾选顺序（去重后）：q2 在 q1 前
        let list_pos = ctx.find("完整 id 列表").unwrap();
        let tail = &ctx[list_pos..];
        let p2 = tail.find("q2").unwrap();
        let p1 = tail.find("q1").unwrap();
        assert!(p2 < p1);
    }

    #[test]
    fn inbox_selection_context_reads_stems() {
        let tmp = tempfile::tempdir().unwrap();
        let v = crate::vault::Vault::create(&tmp.path().join("vault")).unwrap();
        // 一道正常题（带 frontmatter + 答案节）+ 一道缺文件（应计入 missing）
        let qdir = v.inbox_dir().join("batch-1").join("q_a1");
        std::fs::create_dir_all(&qdir).unwrap();
        std::fs::write(
            qdir.join("question.md"),
            "---\nid: a1\n---\n\n求 $\\int x\\,dx$ 并说明依据。\n## 答案\n$x^2/2$",
        )
        .unwrap();
        let ctx = build_inbox_selection_context(&["batch-1/a1".into(), "batch-1/ghost".into()], &v)
            .unwrap();
        assert!(ctx.contains("【待入库选中】"), "应有块头: {ctx}");
        assert!(ctx.contains("batch-1/a1"), "应有完整键: {ctx}");
        assert!(ctx.contains("求 $\\int x\\,dx$"), "应有题干: {ctx}");
        assert!(!ctx.contains("x^2/2"), "答案节应被截掉: {ctx}");
        assert!(
            ctx.contains("1 个未在待入库目录中找到"),
            "缺文件应计入 missing: {ctx}"
        );
        // 空选中不拼块
        assert_eq!(build_inbox_selection_context(&[], &v).unwrap(), "");
        // 去重：同一键重复传只出现一次
        let ctx2 =
            build_inbox_selection_context(&["batch-1/a1".into(), "batch-1/a1".into()], &v).unwrap();
        assert_eq!(ctx2.matches("[batch-1/a1]").count(), 1, "应去重: {ctx2}");
    }

    /// v0.41.3 待入库题元数据写工具：字段补丁 + chapter 白名单约束 + 不记 WriteLog。
    #[test]
    fn inbox_meta_tool_patches_with_chapter_whitelist() {
        let (_tmp, v) = test_vault(); // 索引里已有章节 极限 / 微分
        let qdir = v.inbox_dir().join("batch-9").join("q_x1");
        std::fs::create_dir_all(&qdir).unwrap();
        std::fs::write(
            qdir.join("question.md"),
            "---\nid: x1\ntype: 计算题\nchapter: 极限\ndifficulty: 2\n---\n\n求极限。\n",
        )
        .unwrap();
        let db = v.open_index().unwrap();
        let mut log = WriteLog::default();

        // 正常补丁：chapter 命中现有目录、难度/知识点/分值修改
        let args = r#"{"key":"batch-9/x1","fields":{"chapter":"微分","difficulty":4,"knowledge":["中值定理"],"score":null}}"#;
        let (out, wrote) = execute_write_tool(
            "update_inbox_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote && out.contains("\"updated\":1"));
        let text = std::fs::read_to_string(qdir.join("question.md")).unwrap();
        let doc = frontmatter::parse_question(&text).unwrap();
        assert_eq!(doc.meta.chapter.as_deref(), Some("微分"));
        assert_eq!(doc.meta.difficulty, Some(4));
        assert_eq!(doc.meta.knowledge, vec!["中值定理"]);
        assert_eq!(doc.meta.score, None);
        assert!(doc.meta.updated.is_some());
        assert_eq!(
            doc.body.trim_start(),
            "求极限。\n",
            "正文应原样保留: {:?}",
            doc.body
        );

        // 发明新章节 → 被白名单约束清空（不入库的题不允许出现新章节）
        let args = r#"{"key":"batch-9/x1","fields":{"chapter":"不存在的章节"}}"#;
        execute_write_tool(
            "update_inbox_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        let text = std::fs::read_to_string(qdir.join("question.md")).unwrap();
        let doc = frontmatter::parse_question(&text).unwrap();
        assert_eq!(doc.meta.chapter, None, "未命中白名单的章节应清空: {text}");

        // 空串 = 显式清章节
        let args = r#"{"key":"batch-9/x1","fields":{"chapter":"微分"}}"#;
        execute_write_tool(
            "update_inbox_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        let args = r#"{"key":"batch-9/x1","fields":{"chapter":""}}"#;
        execute_write_tool(
            "update_inbox_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        let text = std::fs::read_to_string(qdir.join("question.md")).unwrap();
        assert_eq!(
            frontmatter::parse_question(&text).unwrap().meta.chapter,
            None
        );

        // 不存在的 key → 报错且不算写
        let args = r#"{"key":"batch-9/ghost","fields":{"difficulty":3}}"#;
        let res = execute_write_tool(
            "update_inbox_question_meta",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        );
        assert!(res.is_err() || res.unwrap().1 == false);

        // v0.26.3 决策：待入库编辑不记 WriteLog（git 只在确认入库时提交）
        assert_eq!(log.changed, 0, "待入库编辑不应计入 WriteLog");
    }

    /// v0.41.3 待入库题正文写工具：整替 + 「## 答案」忠实性红线。
    #[test]
    fn inbox_body_tool_replaces_and_guards_answer() {
        let (_tmp, v) = test_vault();
        let qdir = v.inbox_dir().join("batch-9").join("q_x2");
        std::fs::create_dir_all(&qdir).unwrap();
        std::fs::write(
            qdir.join("question.md"),
            "---\nid: x2\n---\n\n计算 $1+1$。\n\n## 答案\n\n2。\n",
        )
        .unwrap();
        let db = v.open_index().unwrap();
        let mut log = WriteLog::default();

        // 正常整替（保留答案节、修订内容）
        let args = r#"{"key":"batch-9/x2","body":"计算 $2+2$。\n\n## 答案\n\n4。\n"}"#;
        let (out, wrote) = execute_write_tool(
            "update_inbox_question_body",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .unwrap();
        assert!(wrote && out.contains("\"updated\":1"));
        let text = std::fs::read_to_string(qdir.join("question.md")).unwrap();
        let doc = frontmatter::parse_question(&text).unwrap();
        assert!(doc.body.contains("计算 $2+2$。"));
        assert!(doc.body.contains("## 答案"));
        assert_eq!(doc.meta.id, "x2", "frontmatter 不应被正文工具改动");

        // 整节丢弃答案 → 拒绝
        let args = r#"{"key":"batch-9/x2","body":"计算 $3+3$。\n"}"#;
        let res = execute_write_tool(
            "update_inbox_question_body",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        );
        assert!(res.is_err(), "丢弃答案节必须被拒绝: {res:?}");
        let text = std::fs::read_to_string(qdir.join("question.md")).unwrap();
        assert!(text.contains("4。"), "被拒绝后文件不应变动");

        // 空正文 → 拒绝
        let args = r#"{"key":"batch-9/x2","body":"  "}"#;
        assert!(execute_write_tool(
            "update_inbox_question_body",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .is_err());

        // 越界 key（路径穿越）→ 拒绝
        let args = r#"{"key":"batch-9/../escape","body":"x"}"#;
        assert!(execute_write_tool(
            "update_inbox_question_body",
            args,
            &v,
            &db,
            &no_hooks(WriteMode::Yolo),
            &mut log,
        )
        .is_err());
    }

    #[test]
    fn selection_context_empty_and_caps() {
        let (_tmp, v) = test_vault();
        let db = v.open_index().unwrap();
        // 空选中 → 空串（调用方不拼块）
        assert_eq!(build_selection_context(&[], &db).unwrap(), "");

        // 预览截断：造 120 个 id（只有 3 个真实存在，预览按命中数截断说明仍应出现）
        let many: Vec<String> = (0..120).map(|i| format!("fake{i:03}")).collect();
        let ctx = build_selection_context(&many, &db).unwrap();
        assert!(ctx.contains("勾选了 120 道题"));

        // id 列表 1000 上限：1500 个 id → 提示分批
        let lots: Vec<String> = (0..1500).map(|i| format!("fake{i:04}")).collect();
        let ctx = build_selection_context(&lots, &db).unwrap();
        assert!(ctx.contains("超过 1000 上限"));
        assert!(ctx.contains("建议分批处理"));
    }

    #[test]
    fn trim_context_never_splits_tool_call_groups() {
        // 构造一条超过 MAX_CONTEXT_MESSAGES 的长会话，工具调用组穿插其中，
        // 且裁剪点恰好落在组中间（裁剪后窗口以 tool 消息开头）。
        let mut messages = vec![Message::text("system", "系统提示")];
        let mut i = 0;
        while messages.len() <= MAX_CONTEXT_MESSAGES + 1 {
            i += 1;
            let mut m = Message::text("assistant", &format!("第 {i} 轮回答"));
            if i % 3 == 0 {
                m.tool_calls = Some(serde_json::json!([{
                    "id": format!("call_{i}"),
                    "type": "function",
                    "function": {"name": "search_questions", "arguments": "{}"}
                }]));
            }
            messages.push(m);
            if i % 3 == 0 {
                messages.push(Message::tool(
                    Some(format!("call_{i}")),
                    format!("工具结果 {i}"),
                ));
            }
        }
        trim_context(&mut messages);
        // 保留系统提示
        assert_eq!(messages[0].role, "system");
        // 无孤儿 tool 消息：每条 tool 前一条消息必须是带 tool_calls 的 assistant
        for w in 1..messages.len() {
            if messages[w].role == "tool" {
                let prev = &messages[w - 1];
                assert!(
                    prev.role == "assistant" && prev.tool_calls.is_some(),
                    "第 {w} 条是孤儿 tool 消息（前一条不是带 tool_calls 的 assistant）"
                );
            }
        }
        // 无悬空 tool_calls：带 tool_calls 的 assistant 之后必须紧跟至少一条 tool
        for w in 0..messages.len() {
            if messages[w].role == "assistant" && messages[w].tool_calls.is_some() {
                assert_eq!(
                    messages.get(w + 1).map(|m| m.role.as_str()),
                    Some("tool"),
                    "第 {w} 条 assistant 的 tool_calls 没有对应的 tool 回复"
                );
            }
        }
    }
}
