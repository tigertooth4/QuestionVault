//! 页面转写层。MVP 用视觉大模型做"OCR"（版面 + 公式 + 文字一次完成）；
//! 预留 trait 以便接入本地引擎（PaddleOCR-VL 等），本地引擎免 API 成本、可离线。

use crate::llm::{image_data_url, LlmClient, Message};
use anyhow::{Context, Result};
use std::path::Path;

pub trait PageTranscriber: Send + Sync {
    /// 将一页图片转写为 Markdown（公式用 $...$/$$...$$，图形处留 [FIGURE] 占位）。
    fn transcribe(&self, image_path: &Path) -> Result<String>;
}

/// 视觉大模型转写器。
pub struct VisionLlmTranscriber<'a> {
    pub client: &'a LlmClient,
}

const TRANSCRIBE_PROMPT: &str = "\
请将这页试题图片忠实转写为 Markdown。要求：
1. 文字逐字转写，不得臆造、不得省略；
2. 数学公式用 LaTeX：行内 $...$，普通行间公式用 $$...$$；
   含 \\begin{align}、\\begin{align*}、\\begin{alignat}、\\begin{gather}、\\begin{multline} 等
   独立显示环境的公式，必须用 \\[ ... \\] 包裹，不要用 $$ ... $$；
3. 删除渲染器不支持的 \\displaylimits；
4. 图形、表格、几何示意图处插入占位符 [FIGURE]，不要描述图形内容；
5. 保留原有题号结构（如 \"3.\"、\"(2)\"、\"例 5\"）；
6. 只输出 Markdown 正文，不要输出任何解释。";

/// 显示数学环境：这些环境本身已是独立公式，不能再被 $$...$$ 包一层。
const DISPLAY_ENVS: &[&str] = &[
    "align",
    "align*",
    "alignat",
    "alignat*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "flalign",
    "flalign*",
    "eqnarray",
    "eqnarray*",
];

fn has_display_env(tex: &str) -> bool {
    DISPLAY_ENVS
        .iter()
        .any(|env| tex.contains(&format!("\\begin{{{env}}}")))
}

/// OCR 公式规范化：显示环境改用 \[...\]，并去掉 KaTeX 不支持的 \displaylimits。
pub fn normalize_ocr_math(md: &str) -> String {
    let cleaned = md.replace("\\displaylimits", "");
    let mut out = String::with_capacity(cleaned.len());
    let mut rest = cleaned.as_str();
    while let Some(start) = rest.find("$$") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("$$") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = &after[..end];
        if has_display_env(inner) {
            out.push_str("\\[");
            out.push_str(inner);
            out.push_str("\\]");
        } else {
            out.push_str("$$");
            out.push_str(inner);
            out.push_str("$$");
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

impl<'a> PageTranscriber for VisionLlmTranscriber<'a> {
    fn transcribe(&self, image_path: &Path) -> Result<String> {
        let url = image_data_url(image_path)?;
        let msg = Message::vision(TRANSCRIBE_PROMPT, &[url]);
        let text = self
            .client
            .chat(&self.client.cfg.vision_model, &[msg], false)?;
        Ok(normalize_ocr_math(text.trim()))
    }
}

/// 本地 OCR 占位实现：编译期占位，接入 PaddleOCR-VL 等本地引擎时替换。
/// 本地引擎适合：大批量扫描书导入（免 API 成本、可离线、数据不出机）。
pub struct LocalOcrStub;

impl PageTranscriber for LocalOcrStub {
    fn transcribe(&self, _image_path: &Path) -> Result<String> {
        anyhow::bail!("本地 OCR 引擎尚未接入（规划中：PaddleOCR-VL）。请在设置中配置视觉大模型。")
    }
}

/// 本地 PaddleOCR 服务转写器：HTTP 调用常驻 Python sidecar。
/// 服务由 ocr_server::OcrServerHandle 负责拉起，这里只负责逐页请求。
pub struct PaddleServerTranscriber {
    pub url: String,
    client: reqwest::blocking::Client,
}

impl PaddleServerTranscriber {
    pub fn new(url: &str) -> Result<Self> {
        Ok(Self {
            url: url.trim_end_matches('/').to_string(),
            client: reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()?,
        })
    }
}

impl PageTranscriber for PaddleServerTranscriber {
    fn transcribe(&self, image_path: &Path) -> Result<String> {
        use base64::Engine;
        let bytes = std::fs::read(image_path)?;
        let body = serde_json::json!({
            "image": Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
        });
        let resp = self
            .client
            .post(format!("{}/ocr", self.url))
            .json(&body)
            .send()
            .context("PaddleOCR 服务请求失败（服务是否已启动？）")?;
        let v: serde_json::Value = resp.json().context("PaddleOCR 服务返回非 JSON")?;
        if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
            anyhow::bail!("PaddleOCR 服务错误：{err}");
        }
        Ok(normalize_ocr_math(
            v["markdown"].as_str().unwrap_or("").trim(),
        ))
    }
}

/// 把 Markdown 中的图片引用（本地路径或 URL）统一替换为 [FIGURE] 占位。
/// 图形本体由导入管线用原页图片附到题目文件夹，这里只保留位置标记。
pub fn figures_to_placeholders(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(pos) = rest.find("![") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        match after.find("](") {
            Some(mid) => {
                let tail = &after[mid + 2..];
                match tail.find(')') {
                    Some(end) => {
                        out.push_str("[FIGURE]");
                        rest = &tail[end + 1..];
                    }
                    None => {
                        // 未闭合，原样输出剩余部分
                        out.push_str(&rest[pos..]);
                        rest = "";
                    }
                }
            }
            None => {
                out.push_str(&rest[pos..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// PaddleOCR 官方云服务（aistudio）转写器。
///
/// 注意：2026 年起官方云服务已切换为任务制异步 API（POST {base}/api/v2/ocr/jobs，
/// 鉴权 `Authorization: bearer <TOKEN>`），旧的同步 base64 接口
/// （paddleocr-core-service）已下线——对其请求一律返回 HTTP 500，表现为整批
/// "第 N 页转写失败：… 500 Internal Server Error"。
/// 流程：① multipart 上传页面图片创建任务（model = PaddleOCR-VL-1.6）
///       ② 轮询 GET {jobs_url}/{jobId} 直到 done/failed
///       ③ 下载 resultUrl.jsonUrl（JSONL，每行一页），取每页 markdown.text。
pub struct PaddleCloudTranscriber {
    jobs_url: String,
    token: String,
    client: reqwest::blocking::Client,
}

/// 官方默认任务端点。用户配置的 cloud_api_url 仅在本身已是 jobs 端点
/// （含 "ocr/jobs"）时使用；旧同步端点或留空一律回落到这里。
const CLOUD_JOBS_URL: &str = "https://paddleocr.aistudio-app.com/api/v2/ocr/jobs";
const CLOUD_MODEL: &str = "PaddleOCR-VL-1.6";
/// 单页任务最长等待时间（提交 + 轮询整体另受 client 超时约束）。
const JOB_WAIT_SECS: u64 = 280;
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3);

impl PaddleCloudTranscriber {
    pub fn new(api_url: &str, token: &str) -> Result<Self> {
        anyhow::ensure!(!token.trim().is_empty(), "未配置 PaddleOCR 云服务 TOKEN");
        let api_url = api_url.trim();
        let jobs_url = if !api_url.is_empty() && api_url.contains("ocr/jobs") {
            api_url.trim_end_matches('/').to_string()
        } else {
            CLOUD_JOBS_URL.to_string()
        };
        Ok(Self {
            jobs_url,
            token: token.trim().to_string(),
            client: reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()?,
        })
    }

    fn auth(&self) -> String {
        format!("bearer {}", self.token)
    }

    /// 提交识别任务，返回 jobId。
    fn submit_job(&self, image_path: &Path) -> Result<String> {
        let bytes = std::fs::read(image_path)?;
        let filename = image_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "page.png".into());
        let form = reqwest::blocking::multipart::Form::new()
            .text("model", CLOUD_MODEL)
            .text(
                "optionalPayload",
                serde_json::json!({
                    "useDocOrientationClassify": false,
                    "useDocUnwarping": false,
                    "useChartRecognition": false,
                })
                .to_string(),
            )
            .part(
                "file",
                reqwest::blocking::multipart::Part::bytes(bytes)
                    .file_name(filename)
                    .mime_str("application/octet-stream")
                    .context("构建上传表单失败")?,
            );
        let resp = self
            .client
            .post(&self.jobs_url)
            .header("Authorization", self.auth())
            .multipart(form)
            .send()
            .context("PaddleOCR 云服务提交任务失败（网络不可达？）")?;
        let status = resp.status();
        let text = resp.text()?;
        if !status.is_success() {
            let preview: String = text.chars().take(300).collect();
            anyhow::bail!("PaddleOCR 云服务提交任务返回 {status}: {preview}");
        }
        let v: serde_json::Value =
            serde_json::from_str(&text).context("云服务提交任务返回非 JSON")?;
        v["data"]["jobId"]
            .as_str()
            .map(str::to_string)
            .context("云服务提交任务响应缺少 data.jobId")
    }

    /// 轮询任务直到完成，返回结果 JSONL 的 URL。
    fn await_job(&self, job_id: &str) -> Result<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(JOB_WAIT_SECS);
        loop {
            if std::time::Instant::now() > deadline {
                anyhow::bail!("PaddleOCR 云服务任务 {job_id} 等待超时（{JOB_WAIT_SECS} 秒）");
            }
            std::thread::sleep(POLL_INTERVAL);
            let resp = self
                .client
                .get(format!("{}/{}", self.jobs_url, job_id))
                .header("Authorization", self.auth())
                .send()
                .context("查询云服务任务状态失败")?;
            let status = resp.status();
            let text = resp.text()?;
            if !status.is_success() {
                let preview: String = text.chars().take(300).collect();
                anyhow::bail!("查询云服务任务返回 {status}: {preview}");
            }
            let v: serde_json::Value =
                serde_json::from_str(&text).context("云服务任务状态返回非 JSON")?;
            match v["data"]["state"].as_str() {
                Some("done") => {
                    return v["data"]["resultUrl"]["jsonUrl"]
                        .as_str()
                        .map(str::to_string)
                        .context("云服务任务完成但缺少 data.resultUrl.jsonUrl");
                }
                Some("failed") => {
                    let msg = v["data"]["errorMsg"].as_str().unwrap_or("未知原因");
                    anyhow::bail!("PaddleOCR 云服务任务失败：{msg}");
                }
                // pending / running：继续轮询
                _ => {}
            }
        }
    }

    /// 下载 JSONL 结果，拼接所有页的 markdown。
    fn fetch_markdown(&self, jsonl_url: &str) -> Result<String> {
        let text = self
            .client
            .get(jsonl_url)
            .send()
            .context("下载云服务识别结果失败")?
            .text()?;
        let mut pages: Vec<String> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let v: serde_json::Value =
                serde_json::from_str(line).context("云服务识别结果 JSONL 解析失败")?;
            if let Some(arr) = v["result"]["layoutParsingResults"].as_array() {
                for r in arr {
                    if let Some(md) = r["markdown"]["text"].as_str() {
                        if !md.trim().is_empty() {
                            pages.push(md.to_string());
                        }
                    }
                }
            }
        }
        anyhow::ensure!(!pages.is_empty(), "云服务识别结果为空");
        Ok(pages.join("\n\n"))
    }
}

impl PageTranscriber for PaddleCloudTranscriber {
    fn transcribe(&self, image_path: &Path) -> Result<String> {
        let job_id = self.submit_job(image_path)?;
        let jsonl_url = self.await_job(&job_id)?;
        let md = self.fetch_markdown(&jsonl_url)?;
        Ok(normalize_ocr_math(figures_to_placeholders(&md).trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_environments_use_bracket_delimiters() {
        for env in [
            "align", "align*", "alignat", "gather", "multline", "flalign",
        ] {
            let md = format!("$$\n\\begin{{{env}}}\na&=b\\\\\nc&=d\n\\end{{{env}}}\n$$");
            let out = normalize_ocr_math(&md);
            assert!(out.starts_with("\\["), "{env}: {out}");
            assert!(out.ends_with("\\]"), "{env}: {out}");
            assert!(!out.contains("$$"), "{env}: {out}");
        }
    }

    #[test]
    fn ordinary_display_math_is_preserved() {
        let md = "设\n\n$$\nf(x)=x^2\n$$\n\n求导。";
        assert_eq!(normalize_ocr_math(md), md);
    }

    #[test]
    fn displaylimits_is_removed() {
        let md = "\\[\\sum_{n=1}^{\\infty} a_n \\displaylimits\\]";
        assert_eq!(normalize_ocr_math(md), "\\[\\sum_{n=1}^{\\infty} a_n \\]");
    }

    #[test]
    fn placeholders_replace_local_and_url_images() {
        let md = "如图 ![](images/a.png) 所示，且 ![图2](https://x.com/b.png) 有";
        let out = figures_to_placeholders(md);
        assert_eq!(out, "如图 [FIGURE] 所示，且 [FIGURE] 有");
    }

    #[test]
    fn placeholders_leave_text_untouched() {
        let md = "普通文本 ![ 未闭合";
        let out = figures_to_placeholders(md);
        assert!(out.contains("![ 未闭合"));
    }
}
