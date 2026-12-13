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

use quizvault_core::db::IndexDb;
use quizvault_core::model::{SearchFilter, VaultStats, WebDavConfig};
use quizvault_core::sync as qsync;
use quizvault_core::vault::{AppSettings, Vault, VaultLock};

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
}

fn state() -> &'static Mutex<IosState> {
    static STATE: OnceLock<Mutex<IosState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(IosState {
            current: None,
            sync_running: false,
            sync_cancel: Arc::new(AtomicBool::new(false)),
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

/// 启动一次同步（后台线程执行，进度/结果走事件）。
/// full_check = 「同步前全量校验远端」。对应桌面端 sync_start_cmd。
#[uniffi::export]
pub fn qv_sync_start(full_check: bool) -> Result<(), QvError> {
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
        let outcome = run_sync_once(
            &root,
            &cfg,
            full_check,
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
                let quiet = r.uploaded == 0
                    && r.downloaded == 0
                    && r.conflicts.is_empty()
                    && r.errors.is_empty();
                if quiet && !full_check && qsync::should_auto_full_check(&root) {
                    emit_sync_progress("自动校验远端", 0, 0, "（每日自检，全量列举，请稍候）");
                    match run_sync_once(
                        &root,
                        &cfg,
                        true,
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

/// run_sync 的 Merge 方向包装（iPhone 版 v1 只提供合并同步）。
fn run_sync_once(
    root: &Path,
    cfg: &WebDavConfig,
    full_check: bool,
    cancel: &AtomicBool,
    cb: &mut (dyn FnMut(&str, usize, usize, &str) + Send),
    notice: Option<Arc<dyn Fn(String) + Send + Sync>>,
    max_heal: Option<usize>,
) -> Result<qsync::SyncReport> {
    qsync::run_sync(
        root,
        cfg,
        full_check,
        qsync::SyncDirection::Merge,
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
