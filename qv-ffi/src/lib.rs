//! QuestionVault iPhone 原生版 FFI 层（qv-ffi）。
//!
//! 职责：把 `quizvault-core` 的第 1 期只读核心 + WebDAV 同步包成 UniFFI 接口，
//! 供 SwiftUI 前端调用。约定：
//! - 复杂类型一律以 JSON 字符串过边界（serde 序列化），Swift 侧 Codable 解码；
//! - 事件（同步进度/完成）通过 [`QvEventSink`] 回调推给 Swift；
//! - 全局状态（打开的题库、同步运行/取消标志）仿照 src-tauri 的 AppState，
//!   用进程内单例 Mutex 持有。
//!
//! 与桌面端 commands.rs 的对应关系见各函数注释——行为修改时要两边对齐。

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use serde::Serialize;

use quizvault_core::agent as qagent;
use quizvault_core::compose as qcompose;
use quizvault_core::db::IndexDb;
use quizvault_core::frontmatter;
use quizvault_core::model::{
    new_question_id, today, AssistantConfig, ExamSpec, LlmConfig, OcrConfig, ScopeDrawRequest,
    SearchFilter, VaultStats, WebDavConfig,
};
use quizvault_core::pipeline as qpipe;
use quizvault_core::sync as qsync;
use quizvault_core::vault::{AppSettings, Vault, VaultLock};
use std::sync::mpsc;

uniffi::setup_scaffolding!();

// ---------- 错误 ----------

/// 跨 FFI 边界的错误。Swift 侧映射为 QvError.Message(msg)。
#[derive(Debug, uniffi::Error)]
pub enum QvError {
    Message { msg: String },
}

impl std::fmt::Display for QvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QvError::Message { msg } => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for QvError {}

fn err(e: anyhow::Error) -> QvError {
    QvError::Message { msg: format!("{e:#}") }
}

fn msg_err(msg: impl Into<String>) -> QvError {
    QvError::Message { msg: msg.into() }
}

fn lock_err() -> QvError {
    msg_err("内部状态锁被占用，请重试")
}

fn to_json<T: Serialize>(v: &T) -> Result<String, QvError> {
    serde_json::to_string(v).map_err(|e| msg_err(format!("JSON 序列化失败：{e}")))
}

// ---------- 全局状态（仿 src-tauri AppState）----------

struct OpenVault {
    vault: Vault,
    _lock: VaultLock,
    db: IndexDb,
}

struct IosState {
    current: Option<OpenVault>,
    sync_running: bool,
    sync_cancel: Arc<AtomicBool>,
    assistant_running: bool,
    assistant_cancel: Arc<AtomicBool>,
    assistant_session: Arc<Mutex<Vec<quizvault_core::llm::Message>>>,
    /// 挂起的写操作审批（approval_id → 答复通道）；一轮最多一个。
    assistant_approval: Arc<Mutex<Option<(u64, mpsc::Sender<bool>)>>>,
    import_running: bool,
    import_cancel: Arc<AtomicBool>,
}

fn state() -> &'static Mutex<IosState> {
    static STATE: OnceLock<Mutex<IosState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(IosState {
            current: None,
            sync_running: false,
            sync_cancel: Arc::new(AtomicBool::new(false)),
            assistant_running: false,
            assistant_cancel: Arc::new(AtomicBool::new(false)),
            assistant_session: Arc::new(Mutex::new(Vec::new())),
            assistant_approval: Arc::new(Mutex::new(None)),
            import_running: false,
            import_cancel: Arc::new(AtomicBool::new(false)),
        })
    })
}

fn event_sink() -> &'static Mutex<Option<Box<dyn QvEventSink>>> {
    static SINK: OnceLock<Mutex<Option<Box<dyn QvEventSink>>>> = OnceLock::new();
    SINK.get_or_init(|| Mutex::new(None))
}

fn emit(event: serde_json::Value) {
    let guard = match event_sink().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some(sink) = guard.as_ref() {
        sink.on_event(event.to_string());
    }
}

fn emit_sync_progress(phase: &str, done: usize, total: usize, path: &str) {
    emit(serde_json::json!({
        "kind": "sync-progress",
        "phase": phase,
        "done": done,
        "total": total,
        "path": path,
    }));
}

/// Swift 侧实现的事件出口：所有异步事件都以 JSON 字符串推过来，
/// Swift 用 QvEvent 枚举（Codable）解码分发。
#[uniffi::export(callback_interface)]
pub trait QvEventSink: Send + Sync {
    fn on_event(&self, event_json: String);
}

/// 注册事件出口（Swift 启动时调用一次；重复调用覆盖旧的）。
#[uniffi::export]
pub fn qv_set_event_sink(sink: Box<dyn QvEventSink>) {
    if let Ok(mut g) = event_sink().lock() {
        *g = Some(sink);
    }
}

fn with_vault<T>(f: impl FnOnce(&Vault, &IndexDb) -> Result<T>) -> Result<T, QvError> {
    let st = state().lock().map_err(|_| lock_err())?;
    let open = st
        .current
        .as_ref()
        .ok_or_else(|| msg_err("尚未打开题库"))?;
    f(&open.vault, &open.db).map_err(err)
}

fn vault_root() -> Result<std::path::PathBuf, QvError> {
    let st = state().lock().map_err(|_| lock_err())?;
    Ok(st
        .current
        .as_ref()
        .ok_or_else(|| msg_err("尚未打开题库"))?
        .vault
        .root
        .clone())
}

/// 读取 WebDAV 配置；未配置/缺字段时给出与桌面端一致的中文提示。
fn sync_config() -> Result<WebDavConfig, QvError> {
    let cfg = quizvault_core::vault::load_settings();
    let webdav = cfg
        .webdav
        .filter(|w| !w.server_url.trim().is_empty())
        .ok_or_else(|| msg_err("请先在设置的「同步」里填写 WebDAV 服务器"))?;
    if webdav.username.trim().is_empty() || webdav.password.trim().is_empty() {
        return Err(msg_err("请填写 WebDAV 用户名和密码（应用密码）"));
    }
    Ok(webdav)
}

/// 默认题库根目录。iOS 上用 core 的容器路径；其他平台（沙盒联调/测试）
/// 用 QV_VAULT_PATH 环境变量，未设置时用系统临时目录下的开发题库。
fn default_vault_root() -> Result<std::path::PathBuf, QvError> {
    #[cfg(target_os = "ios")]
    {
        quizvault_core::vault::default_vault_path().map_err(err)
    }
    #[cfg(not(target_os = "ios"))]
    {
        if let Ok(p) = std::env::var("QV_VAULT_PATH") {
            if !p.trim().is_empty() {
                return Ok(std::path::PathBuf::from(p));
            }
        }
        Ok(std::env::temp_dir().join("qv-iphone-dev-vault"))
    }
}

// ---------- 题库打开 ----------

#[derive(Serialize)]
struct OpenResult {
    name: String,
    path: String,
    stats: VaultStats,
}

fn open_vault_inner(v: Vault, path: &str) -> Result<String, QvError> {
    let lock = VaultLock::acquire(&v).map_err(err)?;
    let stats = v.scan().map_err(err)?;
    let db = v.open_index().map_err(err)?;
    let mut st = state().lock().map_err(|_| lock_err())?;
    st.current = Some(OpenVault {
        vault: v,
        _lock: lock,
        db,
    });
    drop(st);
    let name = quizvault_core::vault::list_vaults()
        .ok()
        .and_then(|vs| vs.into_iter().find(|v| v.path == path).map(|v| v.name))
        .unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string())
        });
    to_json(&OpenResult {
        name,
        path: path.to_string(),
        stats,
    })
}

/// 打开（必要时创建）容器默认题库 Documents/QuestionVault。对应桌面端 open_default_vault_cmd。
#[uniffi::export]
pub fn qv_open_default_vault() -> Result<String, QvError> {
    let root = default_vault_root()?;
    let v = if root.join("questions").is_dir() {
        Vault::open(&root).map_err(err)?
    } else {
        if root.exists()
            && fs::read_dir(&root).map_err(|e| err(e.into()))?.next().is_some()
        {
            return Err(msg_err(
                "默认题库目录 Documents/QuestionVault 已存在但不是有效题库（缺少 questions/）。请在文件 App 中移除该目录后重试。",
            ));
        }
        Vault::create(&root).map_err(err)?
    };
    let path = root.to_string_lossy().to_string();
    let registered = quizvault_core::vault::list_vaults()
        .map_err(err)?
        .iter()
        .any(|x| x.path == path);
    if !registered {
        quizvault_core::vault::register_vault("默认题库（iPhone）", &root).map_err(err)?;
    }
    quizvault_core::vault::touch_vault(&path).map_err(err)?;
    open_vault_inner(v, &path)
}

/// 打开最近使用的已注册题库；没有可用题库返回 None（停在欢迎页）。对应桌面端 open_last_vault_cmd。
#[uniffi::export]
pub fn qv_open_last_vault() -> Result<Option<String>, QvError> {
    let vaults = quizvault_core::vault::list_vaults().map_err(err)?;
    let picked = vaults
        .into_iter()
        .filter(|v| Path::new(&v.path).join("questions").is_dir())
        .max_by(|a, b| {
            let ka = (
                a.last_opened.clone().unwrap_or_default(),
                quizvault_core::vault::vault_last_updated(Path::new(&a.path)).unwrap_or_default(),
            );
            let kb = (
                b.last_opened.clone().unwrap_or_default(),
                quizvault_core::vault::vault_last_updated(Path::new(&b.path)).unwrap_or_default(),
            );
            ka.cmp(&kb)
        });
    if let Some(reg) = picked {
        let v = Vault::open(Path::new(&reg.path)).map_err(err)?;
        quizvault_core::vault::touch_vault(&reg.path).map_err(err)?;
        return open_vault_inner(v, &reg.path).map(Some);
    }
    // 兼容旧版本：默认题库存在但注册表为空时，仍自动打开。
    let root = default_vault_root()?;
    if !root.join("questions").is_dir() {
        return Ok(None);
    }
    let v = Vault::open(&root).map_err(err)?;
    quizvault_core::vault::register_vault("默认题库（iPhone）", &root).map_err(err)?;
    let path = root.to_string_lossy().to_string();
    quizvault_core::vault::touch_vault(&path).map_err(err)?;
    open_vault_inner(v, &path).map(Some)
}

/// 已注册题库列表（名称/路径/最近打开），供 iPhone 设置页切换题库。
#[uniffi::export]
pub fn qv_list_vaults() -> Result<String, QvError> {
    let vs = quizvault_core::vault::list_vaults().map_err(err)?;
    let rows: Vec<serde_json::Value> = vs
        .iter()
        .map(|v| {
            serde_json::json!({
                "name": v.name,
                "path": v.path,
                "last_opened": v.last_opened,
            })
        })
        .collect();
    to_json(&rows)
}

/// 打开指定路径的已注册题库（切换题库）。
#[uniffi::export]
pub fn qv_open_vault(path: String) -> Result<String, QvError> {
    let v = Vault::open(Path::new(&path)).map_err(err)?;
    quizvault_core::vault::touch_vault(&path).map_err(err)?;
    open_vault_inner(v, &path)
}

fn validate_vault_name(name: &str) -> Result<(), QvError> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
        return Err(msg_err("题库名不能为空、不能含路径分隔符、不能以点开头"));
    }
    Ok(())
}

/// 在容器 Documents 下新建 named 题库并打开。
#[uniffi::export]
pub fn qv_create_vault(name: String) -> Result<String, QvError> {
    let name = name.trim().to_string();
    validate_vault_name(&name)?;
    let parent = default_vault_root()?
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| msg_err("无法确定题库父目录"))?;
    let root = parent.join(&name);
    if root.exists() {
        return Err(msg_err("同名目录已存在，请换个名称或直接切换过去"));
    }
    let v = Vault::create(&root).map_err(err)?;
    let path = root.to_string_lossy().to_string();
    quizvault_core::vault::register_vault(&name, &root).map_err(err)?;
    quizvault_core::vault::touch_vault(&path).map_err(err)?;
    open_vault_inner(v, &path)
}

/// 重命名当前题库目录（同步远端根随之改变），并重开。
#[uniffi::export]
pub fn qv_rename_vault(new_name: String) -> Result<String, QvError> {
    let new_name = new_name.trim().to_string();
    validate_vault_name(&new_name)?;
    let old = vault_root()?;
    let parent = old
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| msg_err("无法确定题库父目录"))?;
    let new = parent.join(&new_name);
    if new.exists() {
        return Err(msg_err("同名目录已存在"));
    }
    // 先释放打开句柄（含文件锁）再改名
    {
        let mut st = state().lock().map_err(|_| lock_err())?;
        st.current = None;
    }
    fs::rename(&old, &new).map_err(|e| err(e.into()))?;
    let old_path = old.to_string_lossy().to_string();
    let new_path = new.to_string_lossy().to_string();
    let _ = quizvault_core::vault::unregister_vault(&old_path);
    quizvault_core::vault::register_vault(&new_name, &new).map_err(err)?;
    quizvault_core::vault::touch_vault(&new_path).map_err(err)?;
    let v = Vault::open(&new).map_err(err)?;
    open_vault_inner(v, &new_path)
}

/// 远端一级题库目录名列表（选取要同步的题库）。
#[uniffi::export]
pub fn qv_sync_remote_vaults() -> Result<String, QvError> {
    let cfg = sync_config()?;
    let names = quizvault_core::sync::list_remote_vaults(&cfg).map_err(err)?;
    to_json(&names)
}

/// 设置远端题库名覆盖（空串 = 跟随本地题库目录名）。
#[uniffi::export]
pub fn qv_set_sync_vault_override(name: String) {
    let trimmed = name.trim().to_string();
    quizvault_core::sync::set_remote_vault_override(if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    });
}

/// 题库统计（题数、章节分布、题型、来源等）。对应桌面端 vault_stats。
#[uniffi::export]
pub fn qv_vault_stats() -> Result<String, QvError> {
    with_vault(|v, _| v.stats()).and_then(|s| to_json(&s))
}

// ---------- 浏览 / 搜索 / 详情 ----------

/// 搜索题目。filter_json 为 SearchFilter 的 JSON（Swift 侧 Codable 编码）；
/// 空 query = 按筛选条件列题。对应桌面端 search_questions。
#[uniffi::export]
pub fn qv_search(query: String, filter_json: String) -> Result<String, QvError> {
    let filter: SearchFilter = serde_json::from_str(&filter_json)
        .map_err(|e| msg_err(format!("筛选参数解析失败：{e}")))?;
    with_vault(|_, db| db.search(&query, &filter)).and_then(|list| to_json(&list))
}

/// 知识点标签聚合（左栏标签云）。
#[uniffi::export]
pub fn qv_knowledge_tags() -> Result<String, QvError> {
    with_vault(|_, db| db.knowledge_tags()).and_then(|list| to_json(&list))
}

/// 题目详情（完整 Markdown 正文 + frontmatter）。对应桌面端 get_question。
#[uniffi::export]
pub fn qv_question(id: String) -> Result<String, QvError> {
    with_vault(|_, db| db.get_question(&id)).and_then(|rec| to_json(&rec))
}

// ---------- 设置 ----------

/// 读取 AppSettings（含 WebDAV 同步配置）。对应桌面端 get_settings。
#[uniffi::export]
pub fn qv_settings() -> Result<String, QvError> {
    to_json(&quizvault_core::vault::load_settings())
}

/// 保存 AppSettings（存系统配置目录的 settings.json）。对应桌面端 save_settings。
#[uniffi::export]
pub fn qv_save_settings(settings_json: String) -> Result<String, QvError> {
    let cfg: AppSettings = serde_json::from_str(&settings_json)
        .map_err(|e| msg_err(format!("设置解析失败：{e}")))?;
    quizvault_core::vault::save_settings(&cfg).map_err(err)?;
    qv_settings()
}

// ---------- WebDAV 同步 ----------

/// 测试连接（会联网，Swift 侧请在后台线程调用）。对应桌面端 sync_test_cmd。
#[uniffi::export]
pub fn qv_sync_test() -> Result<String, QvError> {
    let cfg = sync_config()?;
    let r = qsync::test_connection(&cfg);
    to_json(&r)
}

/// 轻量同步状态检查（GET 清单 + 本地对比，会联网，Swift 侧请在后台线程调用）。
/// 对应桌面端 sync_status_cmd。
#[uniffi::export]
pub fn qv_sync_status() -> Result<String, QvError> {
    let cfg = sync_config()?;
    let root = vault_root()?;
    let r = qsync::sync_status(&root, &cfg);
    to_json(&r)
}

/// 解析同步方向：merge（默认，双向合并）/ push（以本地为准）/ pull（以远端为准）。
fn parse_direction(s: &str) -> Result<qsync::SyncDirection, QvError> {
    match s {
        "merge" | "" => Ok(qsync::SyncDirection::Merge),
        "push" => Ok(qsync::SyncDirection::Push),
        "pull" => Ok(qsync::SyncDirection::Pull),
        other => Err(msg_err(format!("未知同步方向：{other}"))),
    }
}

/// 启动一次同步（后台线程执行，进度/结果走事件）。
/// full_check = 「同步前全量校验远端」；direction = merge/push/pull。
/// 对应桌面端 sync_start_cmd。
#[uniffi::export]
pub fn qv_sync_start(full_check: bool, direction: String) -> Result<(), QvError> {
    let direction = parse_direction(&direction)?;
    {
        let mut st = state().lock().map_err(|_| lock_err())?;
        if st.sync_running {
            return Ok(()); // 已在同步中，忽略重复点击
        }
        st.sync_running = true;
    }
    let prepare = (|| -> Result<(std::path::PathBuf, WebDavConfig), QvError> {
        let cfg = sync_config()?;
        let root = vault_root()?;
        Ok((root, cfg))
    })();
    let (root, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            if let Ok(mut st) = state().lock() {
                st.sync_running = false;
            }
            return Err(e);
        }
    };
    let cancel = {
        let st = state().lock().map_err(|_| lock_err())?;
        st.sync_cancel.store(false, Ordering::SeqCst);
        st.sync_cancel.clone()
    };
    std::thread::spawn(move || {
        // v0.44.14：同步一开始就播报「正在连接远端」——计划构建前也有阶段提示。
        emit_sync_progress("准备", 0, 0, "正在连接远端…");
        let last_counts: Arc<Mutex<(usize, usize)>> = Arc::new(Mutex::new((0, 0)));
        let counts = last_counts.clone();
        let mut cb = move |phase: &str, done: usize, total: usize, path: &str| {
            if let Ok(mut c) = counts.lock() {
                *c = (done, total);
            }
            emit_sync_progress(phase, done, total, path);
        };
        let notice_counts = last_counts.clone();
        let notice: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |msg| {
            let (done, total) = notice_counts.lock().map(|c| *c).unwrap_or((0, 0));
            emit_sync_progress("限流等待", done, total, &msg);
        });
        let is_merge = direction == qsync::SyncDirection::Merge;
        let outcome = run_sync_once(
            &root,
            &cfg,
            full_check,
            direction,
            &cancel,
            &mut cb,
            Some(notice),
            None,
        )
        .map_err(|e| format!("{e:#}"));
        let report = match outcome {
            Ok(mut r) => {
                let mut auto_check = false;
                // v0.44.10 自动收敛：零传输的快速完成后，每天最多一次后台全量校验。
                // 与桌面端一致：仅合并方向做自动校验（镜像方向不做静默二次同步）。
                let quiet = r.uploaded == 0
                    && r.downloaded == 0
                    && r.conflicts.is_empty()
                    && r.errors.is_empty();
                if quiet && !full_check && is_merge && qsync::should_auto_full_check(&root) {
                    emit_sync_progress("自动校验远端", 0, 0, "（每日自检，全量列举，请稍候）");
                    match run_sync_once(
                        &root,
                        &cfg,
                        true,
                        qsync::SyncDirection::Merge,
                        &cancel,
                        &mut cb,
                        Some(notice2(&last_counts)),
                        Some(100), // v0.44.17：每日自动校验补传上限
                    ) {
                        Ok(r2) => {
                            r = r2;
                            auto_check = true;
                        }
                        Err(e) => emit(serde_json::json!({
                            "kind": "sync-error",
                            "message": format!("自动校验失败：{e:#}"),
                        })),
                    }
                }
                serde_json::json!({
                    "kind": "sync-done",
                    "report": r,
                    "autoCheck": auto_check,
                })
            }
            Err(e) => serde_json::json!({ "kind": "sync-error", "message": e }),
        };
        // run_sync 返回的 SyncReport 直接 serde 序列化（字段以 core 为准）。
        if let Ok(mut st) = state().lock() {
            st.sync_running = false;
            st.sync_cancel.store(false, Ordering::SeqCst);
        }
        emit(report);
    });
    Ok(())
}

fn notice2(counts: &Arc<Mutex<(usize, usize)>>) -> Arc<dyn Fn(String) + Send + Sync> {
    let counts = counts.clone();
    Arc::new(move |msg| {
        let (done, total) = counts.lock().map(|c| *c).unwrap_or((0, 0));
        emit_sync_progress("限流等待", done, total, &msg);
    })
}

/// run_sync 的单方向包装（direction 由调用方指定；自动校验固定用 Merge）。
fn run_sync_once(
    root: &Path,
    cfg: &WebDavConfig,
    full_check: bool,
    direction: qsync::SyncDirection,
    cancel: &AtomicBool,
    cb: &mut (dyn FnMut(&str, usize, usize, &str) + Send),
    notice: Option<Arc<dyn Fn(String) + Send + Sync>>,
    max_heal: Option<usize>,
) -> Result<qsync::SyncReport> {
    qsync::run_sync(
        root,
        cfg,
        full_check,
        direction,
        cancel,
        cb,
        notice,
        max_heal,
    )
}

/// 取消进行中的同步（断点指纹已落盘，下次自动续传）。
#[uniffi::export]
pub fn qv_sync_cancel() {
    if let Ok(st) = state().lock() {
        st.sync_cancel.store(true, Ordering::SeqCst);
    }
}

/// 同步是否正在运行（Swift 侧刷新按钮状态用）。
#[uniffi::export]
pub fn qv_sync_running() -> bool {
    state().lock().map(|st| st.sync_running).unwrap_or(false)
}

// ---------- 镜像预览 / 设置同步（v0.48.0）----------

/// 镜像方向（push/pull）执行前的只读预览：将上传/下载/删除多少。
/// 对应桌面端 sync_preview_cmd。
#[uniffi::export]
pub fn qv_sync_preview(direction: String) -> Result<String, QvError> {
    let dir = match direction.as_str() {
        "push" => qsync::SyncDirection::Push,
        "pull" => qsync::SyncDirection::Pull,
        _ => return Err(msg_err("预览仅适用于镜像方向（push/pull）")),
    };
    let cfg = sync_config()?;
    let root = vault_root()?;
    let p = qsync::mirror_preview(&root, &cfg, dir).map_err(err)?;
    to_json(&p)
}

/// 设置同步结果（Swift 侧刷新提示用）。
#[derive(Serialize)]
struct SettingsSyncOutcome {
    action: String,
    remote_path: String,
    updated_at: i64,
    /// embedding 配置变化时旧向量已清空（Swift 侧提示一句即可）
    emb_reset: bool,
}

/// embedding 配置的有效三元组（留空字段回落通用配置），用于判断旧相似索引是否失效。
fn embed_cfg_key(llm: &Option<LlmConfig>) -> (String, String, String) {
    llm.as_ref()
        .map(|l| {
            (
                l.embedding_model.clone().unwrap_or_default(),
                l.embedding_base_url
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| l.base_url.clone()),
                l.embedding_api_key
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| l.api_key.clone()),
            )
        })
        .unwrap_or_default()
}

/// embedding 配置变化时清空旧向量（新旧向量不同分布，混用会让相似度悄悄失真）。
/// 返回是否有向量被清空。
fn clear_embeddings_if_needed(old: &AppSettings, new: &AppSettings) -> bool {
    if embed_cfg_key(&old.llm) == embed_cfg_key(&new.llm) {
        return false;
    }
    with_vault(|_, db| db.clear_embeddings()).map(|n| n > 0).unwrap_or(false)
}

/// 从 WebDAV 拉取应用设置并覆盖本机；设备专属字段（WebDAV 凭据等）保留。
/// 对应桌面端 app_settings_pull_cmd。
#[uniffi::export]
pub fn qv_settings_pull() -> Result<String, QvError> {
    let cfg = sync_config()?;
    let old = quizvault_core::vault::load_settings();
    let mut next = old.clone();
    next.webdav = Some(cfg.clone());
    let report = qsync::pull_app_settings(&cfg, &mut next, &AtomicBool::new(false)).map_err(err)?;
    quizvault_core::vault::save_settings(&next).map_err(err)?;
    let emb_reset = clear_embeddings_if_needed(&old, &next);
    to_json(&SettingsSyncOutcome {
        action: report.action,
        remote_path: report.remote_path,
        updated_at: report.remote_updated_at,
        emb_reset,
    })
}

/// 把当前本机设置上传覆盖 WebDAV 远端文件。对应桌面端 app_settings_push_cmd。
#[uniffi::export]
pub fn qv_settings_push() -> Result<String, QvError> {
    let settings = quizvault_core::vault::load_settings();
    let cfg = sync_config()?;
    let old = settings.clone();
    quizvault_core::vault::save_settings(&settings).map_err(err)?;
    let report =
        qsync::push_app_settings(&cfg, &settings, &AtomicBool::new(false)).map_err(err)?;
    let emb_reset = clear_embeddings_if_needed(&old, &settings);
    to_json(&SettingsSyncOutcome {
        action: report.action,
        remote_path: report.remote_path,
        updated_at: report.remote_updated_at,
        emb_reset,
    })
}

// ---------- 题库助手（v0.48.0，对应桌面端 v0.32.0 起的智能助手）----------

/// 助手配置：助手专用字段配全则覆盖大模型配置，否则回落。
/// 移植自 src-tauri state.rs 的 assistant_cfg。
fn assistant_cfg() -> Result<(LlmConfig, String), QvError> {
    let s = quizvault_core::vault::load_settings();
    let base = s
        .llm
        .clone()
        .ok_or_else(|| msg_err("尚未配置大模型：请在「设置」中填写 base_url 与 API key"))?;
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
    if base.model.trim().is_empty() {
        return Err(msg_err("尚未配置模型名：请在设置的「大模型」中填写 model"));
    }
    Ok((base.clone(), base.model.clone()))
}

/// 写权限配置（移植自 state.rs assistant_write_cfg）。
/// iOS 不编译 git 模块：git_auto_commit 恒 false（agent 内部对 git 也是 cfg 掉的）；
/// python_enabled 恒 false（iOS 无 python3 解释器）。
fn assistant_write_cfg() -> (qagent::WriteMode, bool, bool) {
    let s = quizvault_core::vault::load_settings();
    let a: AssistantConfig = s.assistant.clone().unwrap_or_default();
    (
        qagent::WriteMode::from_config(a.write_mode.as_deref(), a.write_threshold),
        false,
        false,
    )
}

fn assistant_running_set(v: bool) {
    if let Ok(mut st) = state().lock() {
        st.assistant_running = v;
    }
}

/// 发送一条用户消息：后台线程跑 agent 循环（流式 LLM + 工具），
/// 增量/工具/审批/完成/错误经事件推送（kind = "assistant-event"）。
/// selected_json = 选中的题目 id JSON 数组（拼【界面选中】上下文；无选中传 "[]"）。
/// 对应桌面端 assistant_send_cmd。
#[uniffi::export]
pub fn qv_assistant_send(text: String, selected_json: String) -> Result<(), QvError> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(msg_err("消息不能为空"));
    }
    let selected: Vec<String> = serde_json::from_str(&selected_json).unwrap_or_default();
    {
        let mut st = state().lock().map_err(|_| lock_err())?;
        if st.assistant_running {
            return Err(msg_err("助手正在回复中，请先停止或等待本轮完成"));
        }
        st.assistant_running = true;
    }
    let prepared = (|| -> Result<(LlmConfig, String, Vault, std::path::PathBuf, String), QvError> {
        let (cfg, model) = assistant_cfg()?;
        let st = state().lock().map_err(|_| lock_err())?;
        let open = st.current.as_ref().ok_or_else(|| msg_err("尚未打开题库"))?;
        Ok((cfg, model, open.vault.clone(), open.vault.index_path(), text))
    })();
    let (cfg, model, vault, index_path, text) = match prepared {
        Ok(v) => v,
        Err(e) => {
            assistant_running_set(false);
            return Err(e);
        }
    };
    // 【界面选中】上下文块（独立索引连接；失败退回纯文本，不阻塞发送）
    let text = if selected.is_empty() {
        text
    } else {
        let mut ctx = String::new();
        if let Ok(db) = IndexDb::open(&index_path) {
            if let Ok(c) = qagent::build_selection_context(&selected, &db) {
                if !c.is_empty() {
                    ctx.push_str(&c);
                }
            }
        }
        if ctx.is_empty() {
            text
        } else {
            format!("{ctx}\n{text}")
        }
    };
    let (cancel, session, approval) = {
        let st = state().lock().map_err(|_| lock_err())?;
        st.assistant_cancel.store(false, Ordering::SeqCst);
        (
            st.assistant_cancel.clone(),
            st.assistant_session.clone(),
            st.assistant_approval.clone(),
        )
    };
    let (write_mode, git_auto, python_enabled) = assistant_write_cfg();
    std::thread::spawn(move || {
        let outcome = (|| -> Result<qagent::TurnOutcome, String> {
            let client = quizvault_core::llm::LlmClient::new(cfg).map_err(|e| format!("{e:#}"))?;
            let mut session = session.lock().map_err(|e| e.to_string())?;
            // 权限门钩子：审批 = 发事件 + 阻塞等 Swift 答复（可被「停止」打断 → 视为拒绝）
            let hooks = qagent::AgentHooks {
                mode: write_mode,
                approve: &|req| {
                    let (tx, rx) = mpsc::channel::<bool>();
                    {
                        let mut slot = approval.lock().unwrap_or_else(|e| e.into_inner());
                        *slot = Some((req.id, tx));
                    }
                    let mut e = qagent::AgentEvent {
                        kind: "approval".into(),
                        text: Some(req.summary.clone()),
                        tool: Some(req.tool.clone()),
                        tool_args: None,
                        error: None,
                        approval_id: Some(req.id),
                        summary: Some(req.summary.clone()),
                        affected: Some(req.affected),
                        sample_ids: Some(req.sample_ids.clone()),
                        detail: req.detail.clone(),
                    };
                    e.text = Some(req.summary.clone());
                    emit(serde_json::json!({ "kind": "assistant-event", "event": e }));
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_millis(150)) {
                            Ok(allow) => return allow,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if cancel.load(Ordering::SeqCst) {
                                    return false;
                                }
                            }
                            Err(_) => return false,
                        }
                    }
                },
                // iOS 不编译 git 模块：agent 内部不会走到 git 询问，给恒假桩
                ask_git_commit: &|_| false,
                git_auto_commit: git_auto,
                python_enabled,
                on_vault_changed: &|| {
                    emit(serde_json::json!({ "kind": "assistant-vault-changed" }));
                },
            };
            qagent::run_turn(
                &client,
                &model,
                &vault,
                &index_path,
                &mut session,
                &text,
                &cancel,
                &hooks,
                &|ev| {
                    emit(serde_json::json!({ "kind": "assistant-event", "event": ev }));
                },
            )
            .map_err(|e| format!("{e:#}"))
        })();
        match outcome {
            Ok(out) => {
                if out.changed > 0 {
                    emit(serde_json::json!({ "kind": "assistant-vault-changed" }));
                }
            }
            Err(e) => {
                emit(serde_json::json!({
                    "kind": "assistant-event",
                    "event": { "kind": "error", "error": e },
                }));
            }
        }
        {
            let mut slot = approval.lock().unwrap_or_else(|e| e.into_inner());
            *slot = None;
        }
        assistant_running_set(false);
    });
    Ok(())
}

/// 停止当前回复（打断 LLM 流/工具循环；挂起的审批视为拒绝）。
#[uniffi::export]
pub fn qv_assistant_stop() {
    if let Ok(st) = state().lock() {
        st.assistant_cancel.store(true, Ordering::SeqCst);
    }
}

/// 答复写操作审批（approval_id 须与事件里的一致；一轮最多一个挂起）。
#[uniffi::export]
pub fn qv_assistant_approve(approval_id: u64, allow: bool) {
    if let Ok(st) = state().lock() {
        let mut slot = st.assistant_approval.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((id, tx)) = slot.take() {
            if id == approval_id {
                let _ = tx.send(allow);
            }
        }
    }
}

/// 清空会话上下文（新开一轮对话）。对应桌面端 assistant_clear_session_cmd。
#[uniffi::export]
pub fn qv_assistant_clear_session() {
    if let Ok(st) = state().lock() {
        if let Ok(mut s) = st.assistant_session.lock() {
            s.clear();
        }
    }
}

/// 助手是否正在回复。
#[uniffi::export]
pub fn qv_assistant_running() -> bool {
    state()
        .lock()
        .map(|st| st.assistant_running)
        .unwrap_or(false)
}

// ---------- 智能组卷（v0.48.0，对应桌面端组卷工作台的核心动作）----------

/// 已保存的试卷列表。对应桌面端 list_exams。
#[uniffi::export]
pub fn qv_exam_list() -> Result<String, QvError> {
    with_vault(|_, db| db.list_exams()).and_then(|v| to_json(&v))
}

/// 新建试卷（把抽好的题目存下来）。对应桌面端 create_exam。
/// question_ids_json = JSON 字符串数组。scores v1 留空（沿用题目自带分值）。
#[uniffi::export]
pub fn qv_exam_create(name: String, question_ids_json: String) -> Result<String, QvError> {
    let ids: Vec<String> = serde_json::from_str(&question_ids_json)
        .map_err(|e| msg_err(format!("题目 id 列表解析失败：{e}")))?;
    with_vault(|_, db| {
        let spec = ExamSpec {
            id: new_question_id(),
            name,
            question_ids: ids,
            created: today(),
            scores: Vec::new(),
            out_dir: None,
            overrides: Default::default(),
            template: None,
        };
        db.save_exam(&spec)?;
        Ok(spec)
    })
    .and_then(|s| to_json(&s))
}

/// 按 id 列表取题目摘要（保持传入顺序），供已存试卷详情渲染卡片。
#[uniffi::export]
pub fn qv_questions_by_ids(ids_json: String) -> Result<String, QvError> {
    let ids: Vec<String> = serde_json::from_str(&ids_json).map_err(|e| msg_err(format!("ids 解析失败：{e}")))?;
    with_vault(|_, db| {
        let rows = db.summaries_by_ids(&ids)?;
        let map: std::collections::HashMap<String, quizvault_core::model::QuestionSummary> =
            rows.into_iter().map(|q| (q.id.clone(), q)).collect();
        let ordered: Vec<_> = ids.iter().filter_map(|id| map.get(id).cloned()).collect();
        Ok(ordered)
    })
    .and_then(|v| to_json(&v))
}

/// 删除试卷。对应桌面端 delete_exam。
#[uniffi::export]
pub fn qv_exam_delete(id: String) -> Result<(), QvError> {
    with_vault(|_, db| db.delete_exam(&id))
}

/// 组卷候选池：与桌面端 exam_draw_scope 同一查询（章节前缀匹配在 SQL 层完成）。
fn draw_pool(db: &IndexDb, req: &ScopeDrawRequest) -> Result<Vec<quizvault_core::model::QuestionSummary>> {
    db.search(
        "",
        &SearchFilter {
            chapters: req.chapters.clone(),
            qtype: req.qtype.clone(),
            difficulty_min: req.difficulty,
            difficulty_max: req.difficulty,
            knowledge: req.knowledge.iter().cloned().collect(),
            source_sel: Vec::new(),
            has_images: None,
            has_answer: None,
            sort: None,
            sort_asc: None,
            limit: Some(100_000),
        },
    )
}

/// 范围抽题（随机抽 count 道）。req_json = ScopeDrawRequest 的 JSON。
/// 对应桌面端 exam_draw_scope。
#[uniffi::export]
pub fn qv_draw_scope(req_json: String) -> Result<String, QvError> {
    let req: ScopeDrawRequest = serde_json::from_str(&req_json)
        .map_err(|e| msg_err(format!("抽题请求解析失败：{e}")))?;
    with_vault(|_, db| {
        let pool = draw_pool(db, &req)?;
        let used = if req.exclude_used {
            db.used_question_ids()?
        } else {
            Default::default()
        };
        Ok(qcompose::draw_from_scope(&pool, &used, &req))
    })
    .and_then(|r| to_json(&r))
}

/// 换一题：同范围同过滤，排除 exclude_ids，抽 1 道；无候选返回 null。
#[uniffi::export]
pub fn qv_redraw_one(req_json: String) -> Result<Option<String>, QvError> {
    let req: ScopeDrawRequest = serde_json::from_str(&req_json)
        .map_err(|e| msg_err(format!("换题请求解析失败：{e}")))?;
    with_vault(|_, db| {
        let pool = draw_pool(db, &req)?;
        let used = if req.exclude_used {
            db.used_question_ids()?
        } else {
            Default::default()
        };
        Ok(qcompose::redraw_one(&pool, &used, &req))
    })
    .and_then(|q| match q {
        Some(q) => to_json(&q).map(Some),
        None => Ok(None),
    })
}

// ---------- 导入题目 lite（v0.48.0：只支持图片输入）----------

/// 启动一次导入（后台线程，进度走 kind="import-progress" 事件，
/// 完成/失败走 import-done / import-error）。
/// images_json = 页图路径的 JSON 数组（Swift 侧把拍照/相册图片、PDF 渲染页统一成 png/jpg）；
/// source/source_detail = 题目来源（与桌面端导入页同一语义）；
/// screen_exercises = 智能筛选习题页；skip_examples = 不导入例题。
/// 对应桌面端 import_start（输入限定 Images；PDF 由 Swift 侧 PDFKit 拆页）。
#[uniffi::export]
pub fn qv_import_start(
    job_id: String,
    images_json: String,
    source: String,
    source_detail: String,
    screen_exercises: bool,
    skip_examples: bool,
) -> Result<(), QvError> {
    {
        let mut st = state().lock().map_err(|_| lock_err())?;
        if st.import_running {
            return Ok(()); // 已在导入中，忽略重复点击
        }
        st.import_running = true;
    }
    let prepared = (|| -> Result<(Vault, LlmConfig, qpipe::OcrMode, Vec<std::path::PathBuf>), QvError> {
        let settings = quizvault_core::vault::load_settings();
        let cfg = settings
            .llm
            .clone()
            .ok_or_else(|| msg_err("尚未配置大模型：请在「设置」的「大模型」中填写后再导入"))?;
        let ocr_cfg: OcrConfig = settings.ocr.clone().unwrap_or_default();
        // iPhone 版只支持云服务/视觉大模型转写；本地 PaddleOCR sidecar 是桌面端方案
        let ocr = match ocr_cfg.mode.as_str() {
            "paddle" => {
                return Err(msg_err(
                    "iPhone 版不支持本地 PaddleOCR 服务：请在设置的「OCR」里改用「PaddleOCR 云服务」或「视觉大模型」",
                ))
            }
            "vision_llm" => qpipe::OcrMode::VisionLlm,
            _ => qpipe::OcrMode::PaddleCloud {
                api_url: ocr_cfg.cloud_api_url.clone().unwrap_or_default(),
                token: ocr_cfg.cloud_token.clone().unwrap_or_default(),
            },
        };
        let paths: Vec<std::path::PathBuf> = serde_json::from_str(&images_json)
            .map_err(|e| msg_err(format!("图片路径列表解析失败：{e}")))?;
        if paths.is_empty() {
            return Err(msg_err("没有可导入的图片"));
        }
        let st = state().lock().map_err(|_| lock_err())?;
        let vault = st
            .current
            .as_ref()
            .ok_or_else(|| msg_err("尚未打开题库"))?
            .vault
            .clone();
        Ok((vault, cfg, ocr, paths))
    })();
    let (vault, cfg, ocr, paths) = match prepared {
        Ok(v) => v,
        Err(e) => {
            if let Ok(mut st) = state().lock() {
                st.import_running = false;
            }
            return Err(e);
        }
    };
    let cancel = {
        let st = state().lock().map_err(|_| lock_err())?;
        st.import_cancel.store(false, Ordering::SeqCst);
        st.import_cancel.clone()
    };
    let source = if source.trim().is_empty() {
        None
    } else {
        Some(source)
    };
    let source_detail = if source_detail.trim().is_empty() {
        None
    } else {
        Some(source_detail)
    };
    std::thread::spawn(move || {
        let pause = AtomicBool::new(false);
        let outcome = qpipe::run_import(
            &job_id,
            &vault,
            &cfg,
            &qpipe::ImportInput::Images(paths),
            &ocr,
            screen_exercises,
            skip_examples,
            &cancel,
            &pause,
            None,          // chapters：lite 导入无书目 TOC，不约束章节
            source,
            source_detail,
            None,          // force_chapter
            |p| {
                emit(serde_json::json!({ "kind": "import-progress", "progress": p }));
            },
        )
        .map_err(|e| format!("{e:#}"));
        let event = match outcome {
            Ok(report) => serde_json::json!({ "kind": "import-done", "report": report }),
            Err(e) => {
                let cancelled = cancel.load(Ordering::SeqCst) || e.contains(qpipe::CANCEL_MSG);
                serde_json::json!({
                    "kind": "import-error",
                    "message": e,
                    "cancelled": cancelled,
                })
            }
        };
        if let Ok(mut st) = state().lock() {
            st.import_running = false;
            st.import_cancel.store(false, Ordering::SeqCst);
        }
        emit(event);
    });
    Ok(())
}

/// 中断进行中的导入（已完成的页保留在待入库队列）。
#[uniffi::export]
pub fn qv_import_cancel() {
    if let Ok(st) = state().lock() {
        st.import_cancel.store(true, Ordering::SeqCst);
    }
}

/// 导入是否正在运行。
#[uniffi::export]
pub fn qv_import_running() -> bool {
    state().lock().map(|st| st.import_running).unwrap_or(false)
}

/// 待入库队列。对应桌面端 list_inbox。
#[uniffi::export]
pub fn qv_inbox_list() -> Result<String, QvError> {
    with_vault(|v, _| qpipe::list_inbox(v)).and_then(|v| to_json(&v))
}

/// 确认入库一题（移动到 questions/<章节>/，单独索引新题，不做全量重扫）。
/// chapter 为空串 = 沿用题目 frontmatter 里的章节。
/// 对应桌面端 accept_inbox。
#[uniffi::export]
pub fn qv_inbox_accept(
    batch: String,
    question_id: String,
    chapter: String,
) -> Result<(), QvError> {
    let chapter = if chapter.trim().is_empty() {
        None
    } else {
        Some(chapter)
    };
    with_vault(|v, db| {
        let dst = qpipe::accept_inbox_item(v, &batch, &question_id, chapter.as_deref())?;
        let relpath = dst
            .strip_prefix(v.questions_dir())
            .map(|p| p.join("question.md"))
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if relpath.is_empty() {
            return Ok(());
        }
        if let Ok(text) = fs::read_to_string(dst.join("question.md")) {
            if let Ok(doc) = frontmatter::parse_question(&text) {
                let _ = db.upsert_question(&relpath, &doc);
            }
        }
        Ok(())
    })
}

/// 全部入库（逐题移动并单独索引），返回实际入库题数。对应桌面端 inbox_accept_batch。
#[uniffi::export]
pub fn qv_inbox_accept_all() -> Result<u32, QvError> {
    let items = with_vault(|v, _| qpipe::list_inbox(v))?;
    let mut n = 0u32;
    for it in &items {
        if with_vault(|v, db| {
            let dst = qpipe::accept_inbox_item(v, &it.batch, &it.question_id, None)?;
            let relpath = dst
                .strip_prefix(v.questions_dir())
                .map(|p| p.join("question.md"))
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if !relpath.is_empty() {
                if let Ok(text) = fs::read_to_string(dst.join("question.md")) {
                    if let Ok(doc) = frontmatter::parse_question(&text) {
                        let _ = db.upsert_question(&relpath, &doc);
                    }
                }
            }
            Ok(())
        })
        .is_ok()
        {
            n += 1;
        }
    }
    Ok(n)
}

/// 丢弃一题（从待入库删除）。对应桌面端 discard_inbox。
#[uniffi::export]
pub fn qv_inbox_discard(batch: String, question_id: String) -> Result<(), QvError> {
    with_vault(|v, _| qpipe::discard_inbox_item(v, &batch, &question_id))
}

/// 读取待入库题目的 Markdown 原文（详情页展示用）。对应桌面端 read_inbox_question。
#[uniffi::export]
pub fn qv_inbox_question(batch: String, question_id: String) -> Result<String, QvError> {
    with_vault(|v, _| {
        let md = v
            .inbox_dir()
            .join(&batch)
            .join(format!("q_{question_id}"))
            .join("question.md");
        Ok(fs::read_to_string(md)?)
    })
}
