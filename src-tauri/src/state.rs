//! 应用全局状态：当前打开的 vault + 应用级设置。

use quizvault_core::db::IndexDb;
use quizvault_core::llm::Message;
use quizvault_core::model::{AssistantConfig, LlmConfig, OcrConfig};
use quizvault_core::ocr_server::{health, OcrServerHandle};
use quizvault_core::similarity::SimilarityIndex;
use quizvault_core::vault::{AppSettings, Vault, VaultLock};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub struct OpenVault {
    pub vault: Vault,
    #[allow(dead_code)]
    pub _lock: VaultLock,
    pub db: IndexDb,
}

pub struct CachedSimilarityIndex {
    vault: std::path::PathBuf,
    config_key: String,
    revision: u64,
    index: Arc<SimilarityIndex>,
}

pub struct AppState {
    pub current: Mutex<Option<OpenVault>>,
    pub similarity_index: Mutex<Option<CachedSimilarityIndex>>,
    pub settings: Mutex<AppSettings>,
    pub ocr_server: Mutex<Option<OcrServerHandle>>,
    /// 导入任务的中断信号：import_start 重置，import_cancel 置位，管线在页/题粒度上响应
    pub import_cancel: Arc<AtomicBool>,
    /// 导入任务的暂停信号：import_pause 置位、import_resume 清除；管线在页/题/批粒度上等待
    pub import_pause: Arc<AtomicBool>,
    /// 相似索引后台计算的运行标记：embed_start_cmd 置位、后台线程结束时清除，防止重复启动
    pub embed_running: Arc<AtomicBool>,
    /// 待确认队列相似度检测的运行标记：inbox_similarity_start_cmd 置位、后台线程结束时清除
    pub inbox_sim_running: Arc<AtomicBool>,
    /// 批量生成答案的运行标记：generate_answers_start_cmd 置位、后台线程结束时清除
    pub ans_running: Arc<AtomicBool>,
    /// v0.44.0 WebDAV 同步的运行标记与取消信号（sync_start_cmd / sync_cancel_cmd）
    pub sync_running: Arc<AtomicBool>,
    pub sync_cancel: Arc<AtomicBool>,
    /// 智能助手会话（消息历史，含系统提示；assistant_clear_cmd 重置）。
    /// Arc 包装以便克隆进后台线程。
    pub assistant_session: Arc<Mutex<Vec<Message>>>,
    /// 智能助手一轮回答的运行标记：assistant_send_cmd 置位、后台线程结束时清除
    pub assistant_running: Arc<AtomicBool>,
    /// 智能助手本轮的取消信号：assistant_cancel_cmd 置位，agent 循环在轮次之间响应
    pub assistant_cancel: Arc<AtomicBool>,
    /// v0.34.0 写操作审批：后台 agent 线程阻塞等待前端答复（true=允许）。
    /// assistant_send_cmd 发起审批时放入 Sender，assistant_approve_cmd 回填结果。
    pub assistant_approval: Arc<Mutex<Option<(u64, std::sync::mpsc::Sender<bool>)>>>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            current: Mutex::new(None),
            similarity_index: Mutex::new(None),
            settings: Mutex::new(quizvault_core::vault::load_settings()),
            ocr_server: Mutex::new(None),
            import_cancel: Arc::new(AtomicBool::new(false)),
            import_pause: Arc::new(AtomicBool::new(false)),
            embed_running: Arc::new(AtomicBool::new(false)),
            inbox_sim_running: Arc::new(AtomicBool::new(false)),
            ans_running: Arc::new(AtomicBool::new(false)),
            sync_running: Arc::new(AtomicBool::new(false)),
            sync_cancel: Arc::new(AtomicBool::new(false)),
            assistant_session: Arc::new(Mutex::new(vec![Message::text(
                "system",
                quizvault_core::agent::SYSTEM_PROMPT,
            )])),
            assistant_running: Arc::new(AtomicBool::new(false)),
            assistant_cancel: Arc::new(AtomicBool::new(false)),
            assistant_approval: Arc::new(Mutex::new(None)),
        }
    }

    /// v0.34.0 助手写权限模式 + git 设置 + v0.35.0 Python 脚本开关（设置页「助手」标签可配）。
    pub fn assistant_write_cfg(&self) -> (quizvault_core::agent::WriteMode, bool, bool) {
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let a: AssistantConfig = s.assistant.clone().unwrap_or_default();
        (
            quizvault_core::agent::WriteMode::from_config(
                a.write_mode.as_deref(),
                a.write_threshold,
            ),
            a.git_auto_commit.unwrap_or(false),
            a.python_enabled.unwrap_or(false),
        )
    }

    /// 在已打开的 vault 上下文里执行操作。
    pub fn with_vault<T>(
        &self,
        f: impl FnOnce(&Vault, &IndexDb) -> anyhow::Result<T>,
    ) -> Result<T, String> {
        let guard = self.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        f(&open.vault, &open.db).map_err(|e| format!("{e:#}"))
    }

    pub fn similarity_index(
        &self,
        vault: &Vault,
        db: &IndexDb,
        cfg: &LlmConfig,
    ) -> Result<Arc<SimilarityIndex>, String> {
        let key = quizvault_core::db::embedding_config_key(cfg);
        let revision = db.index_revision().map_err(|e| e.to_string())?;
        let mut cached = self.similarity_index.lock().map_err(|e| e.to_string())?;
        if let Some(c) = cached
            .as_ref()
            .filter(|c| c.vault == vault.root && c.config_key == key && c.revision == revision)
        {
            return Ok(c.index.clone());
        }
        let index = Arc::new(SimilarityIndex::build(db, cfg).map_err(|e| format!("{e:#}"))?);
        *cached = Some(CachedSimilarityIndex {
            vault: vault.root.clone(),
            config_key: key,
            revision,
            index: index.clone(),
        });
        Ok(index)
    }

    pub fn llm_cfg(&self) -> Result<LlmConfig, String> {
        let s = self.settings.lock().map_err(|e| e.to_string())?;
        s.llm
            .clone()
            .ok_or_else(|| "尚未配置大模型：请在「设置」中填写 base_url 与 API key".into())
    }

    /// 导入时记住自定义来源（内置选项忽略），立即持久化到 settings.json。
    pub fn remember_source(&self, source: &str) {
        let mut guard = match self.settings.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if guard.remember_custom_source(source) {
            let snapshot = guard.clone();
            drop(guard);
            let _ = quizvault_core::vault::save_settings(&snapshot);
        }
    }

    /// 智能助手的有效配置：助手配置里留空的字段回落到大模型配置（独立 key/模型可配，
    /// 不强制要求用户填两遍）。返回 (LlmClient 配置, 实际模型名)。
    pub fn assistant_cfg(&self) -> Result<(LlmConfig, String), String> {
        let s = self.settings.lock().map_err(|e| e.to_string())?;
        let base = s
            .llm
            .clone()
            .ok_or_else(|| "尚未配置大模型：请在「设置」中填写 base_url 与 API key".to_string())?;
        let a: AssistantConfig = s.assistant.clone().unwrap_or_default();
        if !a.base_url.trim().is_empty()
            && !a.api_key.trim().is_empty()
            && !a.model.trim().is_empty()
        {
            return Ok((
                LlmConfig {
                    base_url: a.base_url,
                    api_key: a.api_key,
                    model: a.model.clone(),
                    ..base
                },
                a.model,
            ));
        }
        // 助手专用字段未配全 → 回落到大模型配置（用其 model 作为助手模型）
        Ok((base.clone(), base.model.clone()))
    }

    pub fn ocr_cfg(&self) -> OcrConfig {
        self.settings
            .lock()
            .ok()
            .and_then(|s| s.ocr.clone())
            .unwrap_or_default()
    }

    /// 确保本地 PaddleOCR 服务在运行（已运行则直接复用），返回服务地址。
    pub fn ensure_ocr(&self) -> Result<String, String> {
        {
            let guard = self.ocr_server.lock().map_err(|e| e.to_string())?;
            if let Some(h) = guard.as_ref() {
                if health(&h.url).map(|h| h.error.is_none()).unwrap_or(false) {
                    return Ok(h.url.clone());
                }
            }
        }
        // 锁外启动（启动可能耗时数分钟），避免阻塞其他锁
        let cfg = self.ocr_cfg();
        let handle = OcrServerHandle::start(&cfg, |_| {}).map_err(|e| format!("{e:#}"))?;
        let url = handle.url.clone();
        let mut guard = self.ocr_server.lock().map_err(|e| e.to_string())?;
        *guard = Some(handle);
        Ok(url)
    }
}
