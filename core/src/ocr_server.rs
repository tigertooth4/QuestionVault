//! 本地 PaddleOCR sidecar 服务的生命周期管理。
//!
//! 模型加载一次、常驻内存；Rust 端通过 HTTP 逐页转写。服务以
//! `--port 0` 启动并把实际端口打印到日志，避免端口冲突。

use crate::model::OcrConfig;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

pub struct OcrServerHandle {
    pub url: String,
    child: Option<Child>,
    pub log_path: PathBuf,
}

impl Drop for OcrServerHandle {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct OcrHealth {
    pub ok: bool,
    pub ready: bool,
    pub pipeline: Option<String>,
    pub error: Option<String>,
}

pub fn health(url: &str) -> Result<OcrHealth> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;
    let resp = client
        .get(format!("{}/health", url.trim_end_matches('/')))
        .send()
        .context("无法连接 OCR 服务")?;
    Ok(resp.json()?)
}

impl OcrServerHandle {
    /// 启动（或接入已手动启动的）OCR 服务；on_log 收到服务日志行（进度展示用）。
    pub fn start(cfg: &OcrConfig, on_log: impl Fn(&str)) -> Result<Self> {
        if let Some(url) = &cfg.server_url {
            // 手动模式：只验证可达
            let h = health(url).context("手动配置的 OCR 服务不可达")?;
            if let Some(e) = h.error {
                bail!("OCR 服务启动失败：{e}");
            }
            on_log(&format!("已连接外部 OCR 服务 {url}"));
            return Ok(Self {
                url: url.clone(),
                child: None,
                log_path: PathBuf::new(),
            });
        }

        let script = find_server_script()?;
        let python = cfg.python_path.clone().unwrap_or_else(|| "python3".into());
        let pipeline = cfg
            .pipeline
            .clone()
            .unwrap_or_else(|| "PP-StructureV3".into());
        let timeout = Duration::from_secs(cfg.startup_timeout_secs.unwrap_or(600));

        // 预占一个空闲端口
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0")?;
            l.local_addr()?.port()
        };

        let log_path = std::env::temp_dir().join(format!("qv-ocr-server-{port}.log"));
        let logf = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)?;
        on_log(&format!(
            "启动 OCR 服务：{python} {}（日志 {log_path:?}）",
            script.display()
        ));

        let mut child = Command::new(&python)
            .arg(&script)
            .args(["--port", &port.to_string(), "--pipeline", &pipeline])
            .stdout(logf.try_clone()?)
            .stderr(logf)
            .spawn()
            .context("无法启动 Python 进程（检查 python_path 与依赖安装）")?;

        // 轮询日志，等待 "listening http://..."（模型首次下载可能耗时数分钟）
        let start = Instant::now();
        let url = loop {
            if let Some(status) = child.try_wait()? {
                let tail = read_log_tail(&log_path, 20);
                bail!("OCR 服务进程提前退出（{status}）。日志尾部：\n{tail}");
            }
            if let Some(u) = parse_listening_url(&log_path) {
                break u;
            }
            if start.elapsed() > timeout {
                let _ = child.kill();
                bail!("OCR 服务启动超时（{} 秒）。若是首次运行，多半是模型下载慢；可调大 startup_timeout_secs 后重试。", timeout.as_secs());
            }
            std::thread::sleep(Duration::from_millis(500));
        };

        // 服务已监听即模型已加载（脚本先加载后监听）；健康检查拿状态
        let h = health(&url)?;
        if let Some(e) = h.error {
            bail!("OCR 模型加载失败：{e}");
        }
        on_log(&format!(
            "OCR 服务就绪：{url}（{}）",
            h.pipeline.unwrap_or_default()
        ));
        Ok(Self {
            url,
            child: Some(child),
            log_path,
        })
    }
}

/// 查找 qv_ocr.py：环境变量 → 可执行文件同级/上级（发布包）→ 开发目录。
pub fn find_server_script() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("QV_OCR_SCRIPT") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Ok(p);
        }
        bail!("QV_OCR_SCRIPT 指向的文件不存在：{p:?}");
    }
    if let Ok(exe) = std::env::current_exe() {
        let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for base in [
            dir.clone(),
            dir.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
        ] {
            for cand in [
                base.join("ocr-server/qv_ocr.py"),
                base.join("../ocr-server/qv_ocr.py"),
            ] {
                if cand.exists() {
                    return Ok(cand);
                }
            }
        }
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ocr-server/qv_ocr.py");
    if dev.exists() {
        return Ok(dev);
    }
    bail!("找不到 ocr-server/qv_ocr.py。请设置环境变量 QV_OCR_SCRIPT 指向它。")
}

fn parse_listening_url(log_path: &std::path::Path) -> Option<String> {
    let file = File::open(log_path).ok()?;
    BufReader::new(file)
        .lines()
        .filter_map(|l| l.ok())
        .filter_map(|l| l.split("listening ").nth(1).map(|s| s.trim().to_string()))
        .last()
}

fn read_log_tail(log_path: &std::path::Path, n: usize) -> String {
    let Ok(file) = File::open(log_path) else {
        return String::new();
    };
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .filter_map(|l| l.ok())
        .collect();
    lines
        .iter()
        .rev()
        .take(n)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}
