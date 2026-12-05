//! OpenAI 兼容接口的 LLM 客户端（阻塞式，供导入管线在后台线程使用）。
//!
//! 选 API key + OpenAI 兼容协议的原因：
//! - 批处理管线需要稳定的 JSON 输出与可预期的成本，协议通用（各家模型均可接入）；
//! - MCP 适合应用内"对话式助手"（模型调用题库工具），在应用层另行接入，
//!   与本客户端共享 QuestionDraft 等数据结构。

use crate::model::LlmConfig;
use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone)]
pub struct Message {
    pub role: String,
    pub content: serde_json::Value,
    /// agent 循环里 assistant 的工具调用轮（OpenAI 消息格式原样回传）；普通消息为 None
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<serde_json::Value>,
    /// tool 角色消息必须携带其应答的 tool_call id（OpenAI 协议要求，DeepSeek 严格校验；
    /// 缺了会报 422 missing field `tool_call_id`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    pub fn text(role: &str, text: &str) -> Self {
        Message {
            role: role.into(),
            content: serde_json::Value::String(text.into()),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    /// tool 角色消息：必须带其应答的 tool_call id（OpenAI 协议要求）。
    pub fn tool(tool_call_id: Option<String>, content: String) -> Self {
        Message {
            role: "tool".into(),
            content: serde_json::Value::String(content),
            tool_calls: None,
            tool_call_id,
        }
    }

    /// 取回消息的纯文本部分（vision 消息取第一个 text 段；无文本返回空串）。
    pub fn text_content(&self) -> &str {
        match &self.content {
            serde_json::Value::String(s) => s,
            serde_json::Value::Array(parts) => parts
                .iter()
                .find_map(|p| p.get("text").and_then(|t| t.as_str()))
                .unwrap_or(""),
            _ => "",
        }
    }

    /// 文本 + 图片（data URL）的多模态消息。
    pub fn vision(text: &str, image_data_urls: &[String]) -> Self {
        let mut parts = vec![serde_json::json!({"type": "text", "text": text})];
        for url in image_data_urls {
            parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": {"url": url}
            }));
        }
        Message {
            role: "user".into(),
            content: serde_json::Value::Array(parts),
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

/// 流式对话的最终结果：完整正文 + 工具调用（OpenAI 格式的 tool_calls，可能有多个）。
#[derive(Debug, Clone)]
pub struct StreamedReply {
    pub content: String,
    pub tool_calls: Option<Vec<serde_json::Value>>,
}

#[derive(Clone)]
pub struct LlmClient {
    client: Client,
    pub cfg: LlmConfig,
}

impl LlmClient {
    pub fn new(cfg: LlmConfig) -> Result<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(300))
            .connect_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { client, cfg })
    }

    fn url(&self, endpoint: &str) -> String {
        format!("{}/{}", self.cfg.base_url.trim_end_matches('/'), endpoint)
    }

    /// embedding 专用接口地址（embedding_base_url 优先，回落 base_url）。
    fn embed_url(&self, endpoint: &str) -> String {
        let base = self
            .cfg
            .embedding_base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.cfg.base_url);
        format!("{}/{}", base.trim_end_matches('/'), endpoint)
    }

    fn post(&self, endpoint: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
        // 导入时逐题结构化是短时间连续请求：429/5xx 若直接失败，整题会退回
        // 「原始转写无元数据」兜底（批量导入里曾因此丢掉 2/3 题目的章节与题型）。
        // 与流式助手保持一致：最多 3 次，退避 2s/4s。
        const MAX_ATTEMPTS: u32 = 3;
        for attempt in 1..=MAX_ATTEMPTS {
            let resp = self
                .client
                .post(self.url(endpoint))
                .bearer_auth(&self.cfg.api_key)
                .json(body)
                .send()
                .context("LLM 请求发送失败（检查网络与 base_url）")?;
            let status = resp.status();
            let text = resp.text()?;
            if status.is_success() {
                return serde_json::from_str(&text).context("LLM 接口返回非 JSON");
            }
            let retryable =
                status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.as_u16() >= 500;
            if !retryable || attempt == MAX_ATTEMPTS {
                let preview: String = text.chars().take(500).collect();
                bail!("LLM 接口返回 {status}（{}）: {preview}", self.url(endpoint));
            }
            std::thread::sleep(Duration::from_secs(2 * attempt as u64));
        }
        unreachable!("LLM 重试循环必然返回")
    }

    /// embedding 请求：独立的接口地址/key（未配置时回落到通用设置）。
    fn embed_post(&self, endpoint: &str, body: &serde_json::Value) -> Result<serde_json::Value> {
        let key = self
            .cfg
            .embedding_api_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.cfg.api_key);
        let url = self.embed_url(endpoint);
        let resp = self
            .client
            .post(&url)
            .bearer_auth(key)
            .json(body)
            .send()
            .context("Embedding 请求发送失败（检查网络与 embedding 接口地址）")?;
        let status = resp.status();
        let text = resp.text()?;
        if !status.is_success() {
            let preview: String = text.chars().take(500).collect();
            // 针对常见服务商给一句可操作的提示；其余情况只提示检查模型/余额
            let hint = if url.contains("deepseek") {
                "；DeepSeek 没有 embedding 接口，请在设置里另配 Embedding 接口地址"
            } else if url.contains("bigmodel.cn") {
                "；智谱账户余额/资源包可能不足，请到 open.bigmodel.cn 控制台充值或领取资源包"
            } else if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.as_u16() == 429 {
                "；若是限流请稍后重试"
            } else {
                "；请检查 Embedding 模型名与账户余额"
            };
            bail!("Embedding 接口返回 {status}（{url}）: {preview}{hint}");
        }
        Ok(serde_json::from_str(&text).context("Embedding 接口返回非 JSON")?)
    }

    /// 普通对话，返回文本。
    pub fn chat(&self, model: &str, messages: &[Message], json_mode: bool) -> Result<String> {
        let mut body = serde_json::json!({
            "model": model,
            "messages": messages,
            "temperature": 0.2,
        });
        if json_mode {
            body["response_format"] = serde_json::json!({"type": "json_object"});
        }
        let resp = self.post("chat/completions", &body)?;
        let content = resp["choices"][0]["message"]["content"]
            .as_str()
            .context("LLM 响应缺少 choices[0].message.content")?;
        Ok(content.to_string())
    }

    /// 流式对话（SSE，供智能助手用）：边接收边回调增量文本；
    /// 返回最终消息的完整文本与 tool_calls（若有）。tools 传 None 表示不带工具。
    /// 注意：工具轮次里模型若同时输出正文，增量会先推给前端（当"思考过程"展示）。
    pub fn chat_stream(
        &self,
        model: &str,
        messages: &[Message],
        tools: Option<&serde_json::Value>,
        on_delta: &mut dyn FnMut(&str),
    ) -> Result<StreamedReply> {
        let mut body = serde_json::json!({
            "model": model,
            "messages": messages,
            "temperature": 0.2,
            "stream": true,
        });
        if let Some(t) = tools {
            body["tools"] = t.clone();
        }
        // 瞬时服务端错误（429/5xx，DeepSeek 高峰期常见 503）自动重试：最多 3 次，退避 2s/4s
        const MAX_ATTEMPTS: u32 = 3;
        let mut resp = None;
        for attempt in 1..=MAX_ATTEMPTS {
            let r = self
                .client
                .post(self.url("chat/completions"))
                .bearer_auth(&self.cfg.api_key)
                .json(&body)
                .send()
                .context("LLM 流式请求发送失败（检查网络与 base_url）")?;
            let status = r.status();
            if status.is_success() {
                resp = Some(r);
                break;
            }
            let preview: String = r.text()?.chars().take(300).collect();
            let retryable =
                status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.as_u16() >= 500;
            if !retryable || attempt == MAX_ATTEMPTS {
                let last_err = format!(
                    "LLM 接口返回 {status}（{}）: {preview}",
                    self.url("chat/completions")
                );
                let hint = if status.as_u16() == 503
                    && self.url("chat/completions").contains("deepseek")
                {
                    "；DeepSeek 当前高峰期繁忙，助手已自动重试仍失败，请稍后重发或临时改用其他服务商"
                } else if retryable {
                    "；已自动重试仍失败，请稍后重试"
                } else {
                    ""
                };
                bail!("{last_err}{hint}");
            }
            std::thread::sleep(std::time::Duration::from_secs(2 * attempt as u64));
        }
        let resp = resp.context("LLM 流式请求未发送")?;
        // blocking Response 实现 io::Read：逐行读 SSE
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(resp);
        let mut content = String::new();
        // tool_calls 按 OpenAI 流式约定分片：index → 累积 id/type/function.{name,arguments}
        let mut tool_parts: std::collections::BTreeMap<u32, (String, String, String)> =
            std::collections::BTreeMap::new();
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .context("LLM 流式响应读取失败")?;
            if n == 0 {
                break; // 流结束
            }
            let line = line.trim();
            if !line.starts_with("data:") {
                continue;
            }
            let payload = line["data:".len()..].trim();
            if payload == "[DONE]" {
                break;
            }
            let Ok(chunk) = serde_json::from_str::<serde_json::Value>(payload) else {
                continue; // 心跳/注释等非 JSON 行忽略
            };
            let Some(choice) = chunk["choices"].as_array().and_then(|c| c.first()) else {
                continue;
            };
            if let Some(delta) = choice["delta"]["content"].as_str() {
                if !delta.is_empty() {
                    content.push_str(delta);
                    on_delta(delta);
                }
            }
            if let Some(tcs) = choice["delta"]["tool_calls"].as_array() {
                for tc in tcs {
                    let idx = tc["index"].as_u64().unwrap_or(0) as u32;
                    let entry = tool_parts.entry(idx).or_default();
                    if let Some(id) = tc["id"].as_str() {
                        if !id.is_empty() {
                            entry.0 = id.to_string();
                        }
                    }
                    if let Some(ty) = tc["type"].as_str() {
                        entry.1 = ty.to_string();
                    }
                    // entry.2 打包 "name\u{1}arguments"：name 只出现在首个分片，arguments 分片追加
                    let (mut name, mut args) = match entry.2.split_once('\u{1}') {
                        Some((n, a)) => (n.to_string(), a.to_string()),
                        None => (entry.2.clone(), String::new()),
                    };
                    if let Some(n) = tc["function"]["name"].as_str() {
                        if !n.is_empty() {
                            name = n.to_string();
                        }
                    }
                    if let Some(a) = tc["function"]["arguments"].as_str() {
                        args.push_str(a);
                    }
                    entry.2 = format!("{name}\u{1}{args}");
                }
            }
        }
        let tool_calls: Vec<serde_json::Value> = tool_parts
            .into_values()
            .filter(|(_, _, packed)| !packed.is_empty())
            .map(|(id, ty, packed)| {
                let (name, args) = packed
                    .split_once('\u{1}')
                    .map(|(n, a)| (n.to_string(), a.to_string()))
                    .unwrap_or((packed.clone(), String::new()));
                serde_json::json!({
                    "id": if id.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(id) },
                    "type": if ty.is_empty() { "function".to_string() } else { ty },
                    "function": { "name": name, "arguments": args },
                })
            })
            .collect();
        if content.trim().is_empty() && tool_calls.is_empty() {
            bail!("模型返回了空内容（服务端可能繁忙），请重新发送");
        }
        Ok(StreamedReply {
            content,
            tool_calls: if tool_calls.is_empty() {
                None
            } else {
                Some(tool_calls)
            },
        })
    }

    /// JSON 模式对话，解析失败自动重试一次（模型偶尔输出带注释的 JSON）。
    pub fn chat_json(&self, model: &str, messages: &[Message]) -> Result<serde_json::Value> {
        let first = self.chat(model, messages, true)?;
        match parse_json_lenient(&first) {
            Ok(v) => Ok(v),
            Err(_) => {
                let retry_msgs = [
                    messages.to_vec(),
                    vec![Message::text(
                        "user",
                        "你的输出不是合法 JSON，请重新输出严格合法的 JSON，不要任何其他内容。",
                    )],
                ]
                .concat();
                let second = self.chat(model, &retry_msgs, true)?;
                parse_json_lenient(&second).context("LLM 两次输出均不是合法 JSON")
            }
        }
    }

    /// 批量 embedding。
    pub fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let model = self
            .cfg
            .embedding_model
            .clone()
            .unwrap_or_else(|| "text-embedding-3-small".into());
        let body = serde_json::json!({"model": model, "input": texts});
        let resp = self.embed_post("embeddings", &body)?;
        let data = resp["data"]
            .as_array()
            .context("embeddings 响应缺少 data")?;
        let mut out = Vec::with_capacity(data.len());
        for item in data {
            let arr = item["embedding"].as_array().context("embedding 格式错误")?;
            out.push(
                arr.iter()
                    .filter_map(|v| v.as_f64().map(|f| f as f32))
                    .collect(),
            );
        }
        Ok(out)
    }

    /// 连通性测试（供设置界面"测试连接"按钮）。
    pub fn ping(&self) -> Result<String> {
        let resp = self.chat(
            &self.cfg.model.clone(),
            &[Message::text("user", "用一句话回答：1+1等于几？")],
            false,
        )?;
        Ok(resp.chars().take(200).collect())
    }
}

/// 去掉模型输出外层的 Markdown 代码围栏（模型常把 JSON 套进 ```json …```）。
fn strip_fences(t: &str) -> &str {
    t.strip_prefix("```json")
        .or_else(|| t.strip_prefix("```JSON"))
        .or_else(|| t.strip_prefix("```Json"))
        .or_else(|| t.strip_prefix("```"))
        .map(str::trim)
        .unwrap_or(t)
}

/// 判断文本中的首个 JSON 值是否完整闭合：完整 JSON 后面跟着解释文字也返回 true；
/// 输出被 max_tokens 截断（半截 JSON，容错解析的配平括号扫描能把它"救活"成
/// 合法的部分数组）返回 false——供调用方识别"解析成功但其实已被截断"的静默丢数据。
pub fn json_value_complete(text: &str) -> bool {
    let unfenced = strip_fences(text.trim());
    let unfenced = unfenced
        .strip_suffix("```")
        .map(str::trim)
        .unwrap_or(unfenced);
    first_json_value(unfenced).is_some()
}

/// 容错解析：剥掉 ```json 代码围栏后解析。
pub fn parse_json_lenient(text: &str) -> Result<serde_json::Value> {
    let t = text.trim();
    // 1) 直接解析（多数模型守规矩，最快路径）
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
        return Ok(v);
    }
    // 2) 去 Markdown 代码围栏：模型常把 JSON 套进 ```json …```，围栏后面还跟着解释文字
    let unfenced = strip_fences(t);
    let unfenced = unfenced
        .strip_suffix("```")
        .map(str::trim)
        .unwrap_or(unfenced);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(unfenced) {
        return Ok(v);
    }
    // 3) 截取第一个完整 JSON 值：从首个 {/[ 起按字符串状态配平括号，
    //    吃掉尾部多出来的解释文字/第二个围栏（"trailing characters" 类错误）
    if let Some(v) = first_json_value(unfenced) {
        return Ok(v);
    }
    bail!(
        "输出不是合法 JSON：{}",
        t.chars().take(200).collect::<String>()
    )
}

/// 从文本中截取第一个括号配平的 JSON 值（跳过前面的杂质，截掉尾部杂质）。
fn first_json_value(t: &str) -> Option<serde_json::Value> {
    let bytes = t.as_bytes();
    let start = bytes.iter().position(|&b| b == b'{' || b == b'[')?;
    let mut stack: Vec<u8> = Vec::new();
    let mut in_str = false;
    let mut esc = false;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => stack.push(b'}'),
            b'[' => stack.push(b']'),
            b'}' | b']' => {
                if stack.last() != Some(&b) {
                    return None; // 括号不配平，放弃
                }
                stack.pop();
                if stack.is_empty() {
                    return serde_json::from_str(&t[start..=i]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

/// 图片文件 → data URL。
pub fn image_data_url(path: &std::path::Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let mime = match path.extension().and_then(|e| e.to_str()) {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/png",
    };
    Ok(format!(
        "data:{mime};base64,{}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_json_lenient_plain() {
        let v = parse_json_lenient(r#"[{"no": 1, "text": "甲"}]"#).unwrap();
        assert_eq!(v[0]["no"], 1);
    }

    #[test]
    fn parse_json_lenient_trailing_junk() {
        // 模型输出合法 JSON 后紧跟解释文字（"trailing characters" 类错误）
        let v = parse_json_lenient("[{\"no\":1}]\n以上是分段结果。").unwrap();
        assert_eq!(v[0]["no"], 1);
        let v2 = parse_json_lenient("{\"questions\": [1, 2]} 希望对你有帮助").unwrap();
        assert_eq!(v2["questions"][1], 2);
    }

    #[test]
    fn parse_json_lenient_fenced_with_trailing() {
        // JSON 套围栏、围栏后又跟文字
        let v = parse_json_lenient("```json\n{\"a\": 1}\n```\n以上。").unwrap();
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn parse_json_lenient_string_with_brackets() {
        // 字符串内部的括号不配平，不能误截
        let v = parse_json_lenient("前缀 {\"text\": \"含}括号[的字符串\"} 后缀").unwrap();
        assert_eq!(v["text"], "含}括号[的字符串");
    }

    #[test]
    fn json_value_complete_detects_truncation() {
        // 完整输出（含围栏、尾部解释文字）都不算截断
        assert!(json_value_complete(r#"[{"no": 1, "text": "甲"}]"#));
        assert!(json_value_complete("[{\"no\":1}]\n以上是分段结果。"));
        assert!(json_value_complete("```json\n{\"a\": 1}\n```\n以上。"));
        // 半截 JSON：配平括号扫描能把它救活成部分数组，但必须判为截断
        // （v0.27.0 修复点：80 页习题被截断只切出 42 题且无任何报错）
        assert!(!json_value_complete(
            "[{\"no\": 1, \"text\": \"甲\"}, {\"no\": 2, \"text\": \"乙\""
        ));
        assert!(!json_value_complete(
            "{\"questions\": [{\"no\": 1}, {\"no\":"
        ));
        assert!(!json_value_complete("```json\n[{\"no\": 1}\n"));
        // 根本不是 JSON：解析本来就失败，交给解析错误路径，不算"截断但可救活"
        assert!(!json_value_complete("根本不是 JSON"));
    }

    fn parse_json_lenient_unbalanced_gives_up() {
        assert!(parse_json_lenient("{\"a\": [}").is_err());
        assert!(parse_json_lenient("根本不是 JSON").is_err());
    }
}
