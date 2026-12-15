//! v0.44.0 WebDAV 双向同步（桌面与 iPad 两端内置同一套同步引擎）。
//!
//! 设计要点：
//! - 手动触发（应用内点「立即同步」），后台线程执行，进度走 sync-progress 事件；
//! - **不传播删除**（v1）：一端删除不影响另一端，靠人工清理，绝不丢数据；
//! - 无同步记录的文件（首次同步 / 换服务器）按 mtime 新者胜，避免存量题库被冲突复制淹没；
//! - 上次同步后**两端都改过** = 冲突：远端版本下载到 `.qb/conflicts/<时间戳>/`，
//!   本地版本上传为 `<路径>.qvconflict-<时间戳>`，双份都保留；
//! - `.qb/`（派生索引 + 锁 + 同步状态自身）与 `.git/`（可选）不参与同步；
//! - 同步状态（路径 → 双端 mtime/size 指纹）存 `.qb/sync_state.json`；
//! - v0.44.6 增量续传：只传差异文件；目录存在性同步内记忆（每文件 1 个 PUT，不再逐级 MKCOL）；
//!   每成功一个文件即更新指纹（每 25 个节流落盘）+ 每 50 个回写远端清单，
//!   中途失败/杀进程后下次同步自动续传；429/503 限流不限次耐心退避 + 全局自适应降速
//!   （坚果云 600 请求/30 分钟，v0.44.12）+ 限流原因实时通知 UI；3 线程并行传输。
//! - v0.44.7 续传精确化：取消前最终落盘指纹；build_plan 信任「已上传成功但清单未记」的
//!   本地指纹（不重传），结束重建时补登进清单一次收敛——停在 N 重开即从总数-N 继续。
//!
//! 协议：PROPFIND（Depth: 1 逐目录遍历，先尝试 Depth: infinity 一次拿全）/ GET / PUT /
//! MKCOL / DELETE（v1 未用）。认证：HTTP Basic（坚果云等服务商使用「应用密码」）。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::model::WebDavConfig;

// ---------------------------------------------------------------------------
// 元数据与同步状态
// ---------------------------------------------------------------------------

/// 远端清单的相对路径（相对 remote_root）。清单由同步引擎在每次同步后回写，
/// 记录「远端现在有哪些文件、各自的 mtime/size」。
const MANIFEST_REL: &str = ".qv-sync/manifest.json";
const MANIFEST_NAME: &str = "manifest.json";
/// 应用级共享设置：放在远程目录根部，与具体题库无关。
const APP_SETTINGS_DIR: &str = "_qv_app";
const APP_SETTINGS_FILE: &str = "settings.json";

/// 断点续传落盘批次：本地指纹每 25 个文件节流落盘一次（磁盘廉价）。
const STATE_BATCH: usize = 25;
/// 远端清单每 50 个文件回写一次（每次 1 个 PUT；批次越小续传粒度越细）。
const MANIFEST_BATCH: usize = 50;

/// 远端清单。两端都用本应用内置引擎同步时，远端只可能被引擎改写，
/// 因此读清单即可知道远端现状，不必每次全量 PROPFIND 逐目录遍历
/// （坚果云免费版限 600 次请求/30 分钟，逐题列目录必超限）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteManifest {
    pub version: u32,
    pub written_at: i64,
    pub files: BTreeMap<String, FileMeta>,
}

/// 测试连接结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DavTestResult {
    pub ok: bool,
    pub message: String,
}

/// 一端的一个文件。rel 为 vault 相对路径（'/' 分隔，无前导斜杠），mtime 为 epoch 秒。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    pub rel: String,
    pub size: u64,
    pub mtime: i64,
}

/// 上次同步成功时该文件在双端的指纹。local/remote 各自 (mtime, size)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncEntry {
    pub local_mtime: i64,
    pub local_size: u64,
    pub remote_mtime: i64,
    pub remote_size: u64,
}

/// 同步状态整体，存 `.qb/sync_state.json`。remote_root 变化时旧记录作废。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncState {
    #[serde(default)]
    pub remote_root: String,
    #[serde(default)]
    pub entries: BTreeMap<String, SyncEntry>,
    /// 上次全量校验（full_check 真实列举远端）完成时间；v0.44.10 自动收敛的判据。
    #[serde(default)]
    pub last_full_check: i64,
}

/// 同步结果报告（sync-done 事件的载荷）。
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub unchanged: usize,
    /// 镜像上传（Push）删除的远端文件数。
    #[serde(default)]
    pub deleted_remote: usize,
    /// 镜像拉取（Pull）删除的本地文件数。
    #[serde(default)]
    pub deleted_local: usize,
    /// 冲突文件（双份都保留，本地副本在 .qb/conflicts/ 下）
    pub conflicts: Vec<String>,
    /// 个别文件失败（整体继续，不中断同步）
    pub errors: Vec<String>,
    /// v0.44.17：本次待传中「此前被标记为已传（上传口径指纹）却在远端缺失」的数量——
    /// 大于 0 说明历史上有过"PUT 成功但文件不在当前远程目录"的上传（如早期配置错误期），
    /// 全量校验会把它们重新上传补齐
    #[serde(default)]
    pub trusted_reuploaded: usize,
    /// v0.44.17：每日自动校验的补传上限（防"标记已传却远端缺失"的病理场景静默重传上千个）
    #[serde(default)]
    pub heal_capped: bool,
    /// heal_capped 时未补传的数量（到设置页勾「同步前全量校验远端」手动继续）
    #[serde(default)]
    pub heal_remaining: usize,
}

// ---------------------------------------------------------------------------
// 同步计划（纯函数，可单测）
// ---------------------------------------------------------------------------

/// 同步方向（手动选择）。Merge = 双向智能合并（mtime 新者胜，删除不传播）；
/// Push = 以本地为准镜像上传（删远端多余）；Pull = 以远端为准镜像拉取（删本地多余）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SyncDirection {
    #[default]
    Merge,
    Push,
    Pull,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    pub uploads: Vec<String>,
    pub downloads: Vec<String>,
    pub conflicts: Vec<String>,
    /// 镜像上传（Push）：远端有、本地无 → 删除远端文件。
    pub deletes_remote: Vec<String>,
    /// 镜像拉取（Pull）：本地有、远端无 → 删除本地文件。
    pub deletes_local: Vec<String>,
    pub unchanged: usize,
    /// 凭本地信任指纹判为"已上传"的文件数（v0.44.10 透明度：sync_status 据此提示依据构成）。
    /// 注意：full_check（真实列举远端）必须禁用信任——否则远端被删的文件会被信任掩盖、永远补不回来。
    pub trusted: usize,
}

/// 镜像计划（纯函数）：让目标端与源端完全一致。相同文件（size+mtime 相等）跳过省流量；
/// 源端有目标端无 → 传输；目标端有源端无 → 删除。Merge 方向不适用（返回空计划）。
pub fn build_mirror_plan(local: &[FileMeta], remote: &[FileMeta], dir: SyncDirection) -> SyncPlan {
    let l: BTreeMap<&str, &FileMeta> = local.iter().map(|m| (m.rel.as_str(), m)).collect();
    let r: BTreeMap<&str, &FileMeta> = remote.iter().map(|m| (m.rel.as_str(), m)).collect();
    let mut plan = SyncPlan::default();
    let same = |a: &FileMeta, b: &FileMeta| a.size == b.size && a.mtime == b.mtime;
    match dir {
        SyncDirection::Push => {
            for (rel, a) in &l {
                match r.get(rel) {
                    Some(b) if same(a, b) => plan.unchanged += 1,
                    _ => plan.uploads.push((*rel).into()),
                }
            }
            for rel in r.keys() {
                if !l.contains_key(rel) {
                    plan.deletes_remote.push((*rel).into());
                }
            }
        }
        SyncDirection::Pull => {
            for (rel, b) in &r {
                match l.get(rel) {
                    Some(a) if same(a, b) => plan.unchanged += 1,
                    _ => plan.downloads.push((*rel).into()),
                }
            }
            for rel in l.keys() {
                if !r.contains_key(rel) {
                    plan.deletes_local.push((*rel).into());
                }
            }
        }
        SyncDirection::Merge => {}
    }
    plan
}

/// 计算同步计划（信任续传指纹）。local/remote 均为 rel → meta 的列表（不要求有序）。
pub fn build_plan(local: &[FileMeta], remote: &[FileMeta], state: &SyncState) -> SyncPlan {
    build_plan_with(local, remote, state, true)
}

/// build_plan 的信任开关版：trust=false（全量校验）时「清单没有但指纹说传过」
/// 一律按待上传处理，远端删除由此真正得到修复。
pub fn build_plan_with(
    local: &[FileMeta],
    remote: &[FileMeta],
    state: &SyncState,
    trust: bool,
) -> SyncPlan {
    let l: BTreeMap<&str, &FileMeta> = local.iter().map(|m| (m.rel.as_str(), m)).collect();
    let r: BTreeMap<&str, &FileMeta> = remote.iter().map(|m| (m.rel.as_str(), m)).collect();
    let mut plan = SyncPlan::default();

    let mut rels: Vec<&str> = l.keys().chain(r.keys()).copied().collect();
    rels.sort_unstable();
    rels.dedup();

    for rel in rels {
        match (l.get(rel), r.get(rel)) {
            (Some(a), None) => match state.entries.get(rel) {
                // 续传信任：上次同步中该文件已 PUT 成功（上传口径指纹 = 本地元数据），
                // 本地又未再改动，只是远端清单因中途失败还没记到它——视为不变，
                // 结束重建时把它补登进清单后彻底收敛（见 run_sync 第 5 步）。
                // trust=false（全量校验）时本分支不生效：远端被删的文件必须重新上传。
                Some(e)
                    if trust
                        && e.local_mtime == a.mtime
                        && e.local_size == a.size
                        && e.remote_mtime == a.mtime
                        && e.remote_size == a.size =>
                {
                    plan.unchanged += 1;
                    plan.trusted += 1;
                }
                _ => plan.uploads.push(rel.into()),
            },
            (None, Some(_)) => plan.downloads.push(rel.into()),
            (Some(a), Some(b)) => match state.entries.get(rel) {
                // 无记录（首次同步/换服务器/状态丢失）：mtime 新者胜，同刻同大小视为相同
                None => {
                    if a.mtime == b.mtime && a.size == b.size {
                        plan.unchanged += 1;
                    } else if a.mtime >= b.mtime {
                        plan.uploads.push(rel.into());
                    } else {
                        plan.downloads.push(rel.into());
                    }
                }
                Some(e) => {
                    let local_changed = a.mtime != e.local_mtime || a.size != e.local_size;
                    // v0.44.16 时钟源修正：上传口径的指纹（remote == local）其远端 mtime
                    // 记的是**本地时钟**，而全量校验的真实列举是**服务器时钟**——两者
                    // 相差几秒就会把整个库误判成"远端变了"→ 集体下载覆盖本地（用户实测
                    // "重新同步、之前的都没了"）。此类指纹只信大小；远端真实缺失仍会在
                    // (Some, None) 分支重新上传，远端真实改大改小会被大小比对抓住。
                    let remote_changed = if b.size != e.remote_size {
                        true
                    } else if e.remote_mtime != e.local_mtime || e.remote_size != e.local_size {
                        // 下载/全量校验口径：远端 mtime 来自真实列举，与 b 同时钟源，可比
                        b.mtime != e.remote_mtime
                    } else {
                        false
                    };
                    match (local_changed, remote_changed) {
                        (false, false) => plan.unchanged += 1,
                        (true, false) => plan.uploads.push(rel.into()),
                        (false, true) => plan.downloads.push(rel.into()),
                        (true, true) => plan.conflicts.push(rel.into()),
                    }
                }
            },
            (None, None) => unreachable!(),
        }
    }
    plan
}

// ---------------------------------------------------------------------------
// 本地遍历
// ---------------------------------------------------------------------------

/// 遍历本地 vault（不含 `.qb/`；`.git/` 仅 sync_git 时包含）。
pub fn walk_local(root: &Path, sync_git: bool) -> Result<Vec<FileMeta>> {
    use walkdir::WalkDir;
    let mut out = Vec::new();
    let it = WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    for e in it.filter_entry(|e| {
        let n = e.file_name().to_str().unwrap_or("");
        n != ".qb" && (sync_git || n != ".git")
    }) {
        let e = e.with_context(|| format!("遍历本地目录失败：{}", root.display()))?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(root)
            .with_context(|| format!("路径越出 vault：{}", e.path().display()))?
            .to_string_lossy()
            .replace('\\', "/");
        let md = e
            .metadata()
            .with_context(|| format!("读取元数据失败：{rel}"))?;
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out.push(FileMeta {
            rel,
            size: md.len(),
            mtime,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// WebDAV 客户端
// ---------------------------------------------------------------------------

struct DavEntry {
    /// percent-decode 后的路径（去掉服务器 origin，仍带 remote 根前缀）
    href: String,
    size: u64,
    /// HTTP 日期字符串（getlastmodified）
    mtime_str: String,
    is_dir: bool,
}

/// v0.45.1：全量列举的诊断信息——写进 .qb/sync.log 定位「列举恒空」类服务器方言问题。
/// 2026-12-03 实锤案例：清单 GET 正常增长而全量列举 remote=0，两者矛盾导致整库被
/// 反复误判「远端缺失」补传（用户 sync.log 五连行）。
#[derive(Default, Debug, Clone)]
pub struct ListingDiag {
    /// 服务器实际返回的条目总数（解析后、自身条目过滤前；infinity 与逐目录累计）
    pub raw_entries: usize,
    /// 首个有结果的 PROPFIND 状态码（207=正常 multistatus；404/410/409=被当作空目录）
    pub first_status: Option<u16>,
    /// 是否走了 Depth: infinity 快路径且服务器接受了
    pub used_infinity: bool,
    /// 服务器返回的前几个 href 样例（诊断前缀匹配问题用，最多 3 个）
    pub sample_hrefs: Vec<String>,
}

impl ListingDiag {
    fn record(&mut self, status: u16, entries: &[DavEntry], infinity: bool) {
        if self.first_status.is_none() {
            self.first_status = Some(status);
        }
        if infinity {
            self.used_infinity = true;
        }
        self.raw_entries += entries.len();
        for e in entries {
            if self.sample_hrefs.len() >= 3 {
                break;
            }
            self.sample_hrefs.push(e.href.clone());
        }
    }
}

pub struct DavClient {
    http: reqwest::blocking::Client,
    base: String,
    auth: String,
    /// v0.44.12 自适应限速（应对坚果云 600 请求/30 分钟）：
    /// 撞过 429 后进入限速模式的最小请求间隔（秒，0 = 全速）。
    /// 每次 429 翻倍（3s→6s→12s→封顶 30s），连续成功 30 次减半直至恢复全速。
    pace_secs: AtomicU64,
    /// 最近一次请求发出时刻（限速闸门用）
    last_req: Mutex<Instant>,
    /// 连续成功请求数（限速衰减用）
    streak: AtomicU64,
    /// 429 退避通知回调（UI 显示"限流等待"而不是疑似卡死；10s 节流）
    notice: Mutex<Option<Arc<dyn Fn(String) + Send + Sync>>>,
    last_notice: Mutex<Instant>,
}

/// 把路径按段做 percent-encode（'/' 保留为分隔符；其余非 ASCII 与保留字符一律 %XX）。
/// 逐段百分号编码，保留 '/'（含开头的 '/'）。
/// 注意：必须保留前导 '/'——base 已去掉结尾的 '/'，若这里再丢前导 '/'，
/// 路径会拼进主机名（如 …/davQuestionVault），坚果云网关对未知路径一律 410 Gone。
fn encode_path(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for (i, seg) in p.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        for &b in seg.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

/// percent-decode（非法序列原样保留）。
fn decode_path(p: &str) -> String {
    let bytes = p.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &p[i + 1..i + 3];
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 题库在远端的子文件夹名 = vault 根目录的文件夹名（如 …/ProblemVault/Test → "Test"）。
/// 无名字（根路径）时兜底 "vault"。每个库同步到「远程目录/<此名>」下。
fn vault_key(vault_root: &Path) -> String {
    vault_root
        .file_name()
        .map(|n| n.to_string_lossy().trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "vault".into())
}

/// 本库在远端实际使用的根：「远程目录（剥重后）/vault_key」；远程目录为空时用 /vault_key。
/// v0.48.1：iPhone 版允许显式指定远端题库名（本地默认题库名与远端不一致时仍能同步），
/// 通过 set_remote_vault_override 设置；桌面端不设置则行为不变。
fn vault_remote_root(cfg: &WebDavConfig, vault_root: &Path) -> String {
    let base = norm_remote_dir_for(&cfg.remote_dir, &cfg.server_url);
    let key = remote_vault_override()
        .unwrap_or_else(|| vault_key(vault_root));
    if base.is_empty() {
        format!("/{key}")
    } else {
        format!("{base}/{key}")
    }
}

static REMOTE_VAULT_OVERRIDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 设置/清除远端题库名覆盖（空串 = 清除，回退到本地目录名）。
pub fn set_remote_vault_override(name: Option<String>) {
    if let Ok(mut g) = REMOTE_VAULT_OVERRIDE.lock() {
        *g = name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
}

fn remote_vault_override() -> Option<String> {
    REMOTE_VAULT_OVERRIDE.lock().ok().and_then(|g| g.clone())
}

/// 列出远端「远程目录」下的一级题库目录名（供 iPhone 版选取要同步的题库）。
/// 排除隐藏目录与 `_qv_app` 等应用内部目录。
pub fn list_remote_vaults(cfg: &WebDavConfig) -> Result<Vec<String>> {
    let client = DavClient::new_with_timeout(cfg, 15)?;
    let base = norm_remote_dir_for(&cfg.remote_dir, &cfg.server_url);
    let dir = if base.is_empty() { "/".to_string() } else { base };
    let (entries, _status) = client.list_dir(&dir)?;
    let mut names: Vec<String> = entries
        .iter()
        .filter(|e| e.is_dir)
        .filter_map(|e| {
            let name = e.href.trim_end_matches('/').rsplit('/').next()?.to_string();
            if name.is_empty() || name.starts_with('.') || name.starts_with('_') {
                None
            } else {
                Some(name)
            }
        })
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

fn norm_remote_dir(dir: &str) -> String {
    let d = dir.trim();
    if d.is_empty() || d == "/" {
        String::new()
    } else {
        format!("/{}", d.trim_matches('/'))
    }
}

/// 规范化远程根目录（含与服务器地址的重复前缀剥离）：
/// 确保前导 '/'、去尾 '/'；若首段与服务器地址的路径尾部按段重复
/// （典型误填：server=…/dav 且 remote_dir=/dav/xxx → 实际打到 …/dav/dav/xxx，
/// 坚果云报 409 AncestorsNotFound），自动剥掉重复段。
fn norm_remote_dir_for(dir: &str, server_url: &str) -> String {
    let mut d = norm_remote_dir(dir);
    // 服务器地址的 path 部分（去掉 scheme://host）
    let surl = server_url.trim();
    let base_path = match surl.find("://") {
        Some(i) => {
            let rest = &surl[i + 3..];
            match rest.find('/') {
                Some(j) => rest[j..].trim_end_matches('/'),
                None => "",
            }
        }
        None => "",
    };
    // 按段剥重：base_path="/dav"、d="/dav/QuestionVault" → "/QuestionVault"；
    // 只剥整段（"/davison" 不能被 "/dav" 剥掉）
    while !base_path.is_empty() && base_path != "/" {
        if d == base_path {
            d = String::new();
            break;
        }
        if let Some(rest) = d.strip_prefix(base_path) {
            if let Some(rest) = rest.strip_prefix('/') {
                d = format!("/{rest}");
                continue;
            }
        }
        break;
    }
    d
}

impl DavClient {
    pub fn new(cfg: &WebDavConfig) -> Result<Self> {
        Self::new_with_timeout(cfg, 60)
    }

    /// timeout_secs：状态检查/测试连接用短超时（10~15s），同步传输用 60s（大文件）。
    pub fn new_with_timeout(cfg: &WebDavConfig, timeout_secs: u64) -> Result<Self> {
        let base = cfg.server_url.trim().trim_end_matches('/').to_string();
        if !base.starts_with("https://") && !base.starts_with("http://") {
            bail!("服务器地址须以 http:// 或 https:// 开头");
        }
        if cfg.username.trim().is_empty() || cfg.password.trim().is_empty() {
            bail!("WebDAV 用户名或密码为空");
        }
        let cred = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            format!("{}:{}", cfg.username.trim(), cfg.password),
        );
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .context("创建 HTTP 客户端失败")?;
        Ok(Self {
            http,
            base,
            auth: format!("Basic {cred}"),
            pace_secs: AtomicU64::new(0),
            last_req: Mutex::new(Instant::now() - Duration::from_secs(60)),
            streak: AtomicU64::new(0),
            notice: Mutex::new(None),
            last_notice: Mutex::new(Instant::now() - Duration::from_secs(60)),
        })
    }

    /// 挂接限流通知回调（v0.44.12）：429 退避时向 UI 播报原因与等待时长。
    pub fn set_notice(&self, n: Arc<dyn Fn(String) + Send + Sync>) {
        if let Ok(mut slot) = self.notice.lock() {
            *slot = Some(n);
        }
    }

    /// 限速闸门：限速模式下保证相邻请求间隔 ≥ pace（分片睡眠，可取消）。
    fn throttle(&self, cancel: &AtomicBool) -> Result<()> {
        let pace = Duration::from_secs(self.pace_secs.load(Ordering::Relaxed));
        if pace.is_zero() {
            return Ok(());
        }
        let wait = match self.last_req.lock() {
            Ok(l) => pace.saturating_sub(l.elapsed()),
            Err(_) => Duration::ZERO,
        };
        let mut remaining = wait;
        while !remaining.is_zero() {
            if cancel.load(Ordering::SeqCst) {
                bail!("已取消");
            }
            let slice = remaining.min(Duration::from_millis(500));
            std::thread::sleep(slice);
            remaining -= slice;
        }
        Ok(())
    }

    /// 撞 429：限速翻倍（3s 起步，封顶 30s）并打断成功计数。
    fn bump_pace(&self) {
        let cur = self.pace_secs.load(Ordering::Relaxed);
        let next = if cur == 0 { 3 } else { (cur * 2).min(30) };
        self.pace_secs.store(next, Ordering::Relaxed);
        self.streak.store(0, Ordering::Relaxed);
    }

    /// 请求成功：连续 30 次成功后限速减半，低于 1s 时恢复全速。
    fn decay_pace(&self) {
        let s = self.streak.fetch_add(1, Ordering::Relaxed) + 1;
        if s >= 30 {
            self.streak.store(0, Ordering::Relaxed);
            let cur = self.pace_secs.load(Ordering::Relaxed);
            if cur > 0 {
                self.pace_secs.store(cur / 2, Ordering::Relaxed);
            }
        }
    }

    /// 限流通知（10s 节流，避免 3 个 worker 刷屏）。
    fn notify_throttled(&self, msg: String) {
        {
            let mut ok = true;
            if let Ok(mut last) = self.last_notice.lock() {
                if last.elapsed() < Duration::from_secs(10) {
                    ok = false;
                } else {
                    *last = Instant::now();
                }
            }
            if !ok {
                return;
            }
        }
        if let Ok(n) = self.notice.lock() {
            if let Some(f) = n.as_ref() {
                f(msg);
            }
        }
    }

    /// 服务器地址的 path 部分（https://host/dav → /dav），与 norm_remote_dir_for 的
    /// 剥重复段逻辑互为表里：remote_root 里被剥掉的正是这段。
    fn base_path(&self) -> &str {
        match self.base.find("://") {
            Some(i) => {
                let rest = &self.base[i + 3..];
                match rest.find('/') {
                    Some(j) => rest[j..].trim_end_matches('/'),
                    None => "",
                }
            }
            None => "",
        }
    }

    /// 服务器 PROPFIND 响应 href 体系下的路径 = base_path + remote_path。
    /// URL 拼接只需要 remote_path（base 已含 path 前缀），但服务器返回的 href
    /// 总是带同一前缀（如 /dav/QuestionVault/MA/...）——只有拼上 base_path
    /// 后的「规范前缀」才能与 href 做 strip_prefix 比较。
    /// v0.44.4 起 remote_root 剥掉了 /dav 段，直接拿它比较会全部失配、
    /// 列举恒为空（2026-12-03 sync.log diag 实锤：status 207、raw 16、
    /// href 全带 /dav 前缀，remote_root 却是 /QuestionVault/MA）。
    fn canonical(&self, remote_path: &str) -> String {
        format!("{}{}", self.base_path(), remote_path)
    }

    fn url(&self, remote_path: &str) -> String {
        // remote_path 形如 "/dav/QuestionVault/x.md"（已含 remote 根）
        format!("{}{}", self.base, encode_path(remote_path))
    }

    fn dav_method(s: &'static str) -> reqwest::Method {
        reqwest::Method::from_bytes(s.as_bytes()).expect("合法 HTTP 方法名")
    }

    /// 执行一次 PROPFIND 并解析 multistatus。返回 (原始条目，含目录自身, 状态码)。
    /// 目录不存在的多种服务器方言都返回空条目 + 状态码（供上层当空目录处理）：
    /// 404 标准；410 坚果云 Gone；409 AncestorsNotFound（坚果云对祖先缺失的路径）。
    fn propfind_depth(&self, remote_dir: &str, depth: &str) -> Result<(Vec<DavEntry>, u16)> {
        let resp = self
            .http
            .execute(
                self.propfind_request(remote_dir, depth)
                    .build()
                    .context("构造 PROPFIND 请求失败")?,
            )
            .with_context(|| format!("PROPFIND {remote_dir} 网络错误"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::GONE
            || status == reqwest::StatusCode::CONFLICT
        {
            return Ok((Vec::new(), status.as_u16()));
        }
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            bail!("PROPFIND {remote_dir} 返回 206 Partial Content：该目录条目超过服务器单页上限（坚果云为 750），请拆散该目录后再同步");
        }
        if status != reqwest::StatusCode::MULTI_STATUS {
            let t = resp.text().unwrap_or_default();
            bail!(
                "PROPFIND {remote_dir} 返回 {status}{}：{}",
                status_hint(status),
                t.chars().take(200).collect::<String>()
            );
        }
        let text = resp.text().context("读取 PROPFIND 响应失败")?;
        Ok((parse_multistatus(&text), status.as_u16()))
    }

    /// PROPFIND Depth:1 列一个目录。返回 (除去目录自身外的条目, 服务器状态码)。
    /// 坚果云方言（2026-12-03 sync.log diag 实锤）：Depth:1 被当作 Depth:0，
    /// 只回目录自身条目；而它的 Depth:infinity 恰好等价于标准 Depth:1（回一层子项）。
    /// 因此 Depth:1 除自身外一无所获时，用 infinity 重试一次当 Depth:1 用。
    fn list_dir(&self, remote_dir: &str) -> Result<(Vec<DavEntry>, u16)> {
        let canonical = self.canonical(remote_dir);
        let (entries, status) = self.propfind_depth(remote_dir, "1")?;
        if status == reqwest::StatusCode::MULTI_STATUS.as_u16()
            && entries
                .iter()
                .all(|e| is_self_href(&e.href, remote_dir, &canonical))
        {
            // Depth:1 只见自身（或目录本空）：infinite 重试。空目录会多付一次请求，
            // 但换回的是「非空目录不再被当空目录」的正确性。
            if let Ok((entries2, status2)) = self.propfind_depth(remote_dir, "infinity") {
                if status2 == reqwest::StatusCode::MULTI_STATUS.as_u16() {
                    let mut es = entries2;
                    es.retain(|e| !is_self_href(&e.href, remote_dir, &canonical));
                    return Ok((es, status2));
                }
            }
        }
        let mut es = entries;
        es.retain(|e| !is_self_href(&e.href, remote_dir, &canonical));
        Ok((es, status))
    }

    /// 构造 PROPFIND 请求（list_dir / probe / list_all 的 infinity 尝试共用）。
    fn propfind_request(
        &self,
        remote_path: &str,
        depth: &str,
    ) -> reqwest::blocking::RequestBuilder {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;
        // v0.45.1：集合 URL 必须带尾斜杠——坚果云对无斜杠的 PROPFIND 只返回目录自身
        // （Depth:1 被当作 Depth:0），全量列举恒为空 → 整库被误判「远端缺失」反复补传
        // （2026-12-03 用户 sync.log 实锤：清单 GET 正常、列举 remote=0）。
        // 本方法的调用方（list_dir / probe / list_all）探的全是目录，统一补斜杠无副作用。
        let path = if remote_path.ends_with('/') {
            remote_path.to_string()
        } else {
            format!("{remote_path}/")
        };
        self.http
            .request(Self::dav_method("PROPFIND"), self.url(&path))
            .header("Depth", depth)
            .header("Authorization", &self.auth)
            .header("Content-Type", "application/xml")
            .body(body)
    }

    /// 只探测状态码，不解析响应体（测试连接用）。
    fn probe(&self, remote_path: &str, depth: &str) -> Result<reqwest::StatusCode> {
        let resp = self
            .http
            .execute(
                self.propfind_request(remote_path, depth)
                    .build()
                    .context("构造 PROPFIND 请求失败")?,
            )
            .context("网络错误")?;
        Ok(resp.status())
    }

    /// 全量列出 remote 根下所有文件。先尝试 Depth: infinity 一次拿全，
    /// 失败（多数服务器禁用 infinity）则退化为逐目录 Depth:1 遍历。
    /// diag 记录服务器实际响应（状态码/原始条目数/样例 href），写入 .qb/sync.log 供远程诊断。
    pub fn list_all(
        &self,
        remote_root: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str, usize, usize),
        diag: &mut ListingDiag,
    ) -> Result<Vec<FileMeta>> {
        // 服务器 href 体系下的根前缀（含 base 的 path 段，如 /dav/QuestionVault/MA）。
        // 一切 strip_root 比较都在这个前缀上进行——v0.44.4 剥段后的 remote_root
        // 少了 /dav，直接比较会全灭（2026-12-03 sync.log diag 实锤根因）。
        let href_root = self.canonical(remote_root);

        // infinity 尝试：一次拿全树（集合 URL 尾斜杠由 propfind_request 保证）。
        // 坚果云实测只返回一层子项（1934 文件的库 raw=16），所以结果里必须
        // 含嵌套路径（rel 带 /）才采信为真递归；否则退化为逐目录遍历。
        // 仅有顶层文件的库会误判→遍历兜底，只是慢一点，不会错。
        let infinity = self
            .http
            .execute(
                self.propfind_request(remote_root, "infinity")
                    .build()
                    .context("构造 PROPFIND 请求失败")?,
            )
            .ok()
            .filter(|r| r.status() == reqwest::StatusCode::MULTI_STATUS)
            .and_then(|r| r.text().ok())
            .map(|t| parse_multistatus(&t));
        if let Some(entries) = infinity {
            diag.record(reqwest::StatusCode::MULTI_STATUS.as_u16(), &entries, true);
            let files = entries_to_files(entries, &href_root);
            let has_nested = files.iter().any(|f| f.rel.contains('/'));
            if !files.is_empty() && has_nested {
                return Ok(files);
            }
        }

        // 逐目录遍历。栈里存「相对 remote_root 的相对路径」（空串 = 根目录），
        // 不能存服务器 href——href 带 /dav 前缀，直接喂回 url() 会拼出 /dav/dav/...。
        let mut out = Vec::new();
        let mut dirs: Vec<String> = vec![String::new()];
        let mut scanned = 0usize;
        while let Some(rel) = dirs.pop() {
            if cancel.load(Ordering::SeqCst) {
                bail!("已取消");
            }
            let dir = if rel.is_empty() {
                remote_root.to_string()
            } else {
                format!("{remote_root}/{rel}")
            };
            let (entries, status) = self.list_dir(&dir)?;
            diag.record(status, &entries, false);
            scanned += 1;
            progress("扫描远端", scanned, scanned);
            // 当前目录在 href 体系下的前缀（含 /dav），用于从子项 href 里剥名字
            let dir_canonical = self.canonical(&dir);
            for e in entries {
                if e.is_dir {
                    let Some(name) = strip_root(&e.href, &dir_canonical) else {
                        continue;
                    };
                    let child_rel = if rel.is_empty() {
                        name
                    } else {
                        format!("{rel}/{name}")
                    };
                    if child_rel.matches('/').count() > 64 {
                        continue; // 目录深度保护
                    }
                    dirs.push(child_rel);
                } else {
                    let Some(full_rel) = strip_root(&e.href, &href_root) else {
                        continue;
                    };
                    let mtime = httpdate::parse_http_date(&e.mtime_str)
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    out.push(FileMeta {
                        rel: full_rel,
                        size: e.size,
                        mtime,
                    });
                }
            }
        }
        out.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(out)
    }

    /// GET 下载并回写本地 mtime（下次比对才不至于被当成本地新改动回传）。
    pub fn download(
        &self,
        remote_path: &str,
        local_path: &Path,
        mtime_secs: i64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .get(self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .build()
                    .expect("构造 GET 请求失败")
            },
            &format!("下载：{remote_path}"),
            cancel,
        )?;
        let status = resp.status();
        if !status.is_success() {
            bail!("下载 {remote_path} 返回 {status}");
        }
        let bytes = resp
            .bytes()
            .with_context(|| format!("读取下载内容失败：{remote_path}"))?;
        if let Some(parent) = local_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("创建目录失败：{}", parent.display()))?;
        }
        fs::write(local_path, &bytes)
            .with_context(|| format!("写入文件失败：{}", local_path.display()))?;
        // v0.44.11：filetime 弃用，换 std 内置 set_modified（File::set_modified，
        // Rust 1.75+ 稳定；注意 std::fs::set_times 自由函数至今 nightly-only，不能用）
        let t = UNIX_EPOCH + Duration::from_secs(mtime_secs.max(0) as u64);
        let _ = fs::OpenOptions::new()
            .write(true)
            .open(local_path)
            .and_then(|f| f.set_modified(t)); // 回写失败不阻断
        Ok(())
    }

    /// 确保远端文件的父目录链存在，只补真正缺失的层级。
    /// ensured = 本次同步已确认存在的远端目录集合（由远端清单预填，随 MKCOL 增长）：
    /// 已确认的目录零请求，只有全新目录才每级一次 MKCOL——这是「每文件 1 个 PUT」的关键。
    pub fn ensure_parent_dirs(
        &self,
        remote_file: &str,
        ensured: &Mutex<HashSet<String>>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let Some((parent, _)) = remote_file.rsplit_once('/') else {
            return Ok(());
        };
        if parent.is_empty() {
            return Ok(());
        }
        let chain = {
            let set = ensured
                .lock()
                .map_err(|_| anyhow::anyhow!("目录记忆锁中毒"))?;
            missing_dir_chain(parent, &set)
        };
        for d in chain {
            if cancel.load(Ordering::SeqCst) {
                bail!("已取消");
            }
            self.mkcol_one(&d, cancel)?;
            if let Ok(mut set) = ensured.lock() {
                set.insert(d);
            }
        }
        Ok(())
    }

    /// PUT 上传（父目录须先经 ensure_parent_dirs 确保）。
    pub fn upload(&self, local_path: &Path, remote_path: &str, cancel: &AtomicBool) -> Result<()> {
        let bytes = fs::read(local_path)
            .with_context(|| format!("读取文件失败：{}", local_path.display()))?;
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .request(Self::dav_method("PUT"), self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .body(bytes.clone())
                    .build()
                    .expect("构造 PUT 请求失败")
            },
            &format!("上传：{remote_path}"),
            cancel,
        )?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NO_CONTENT) {
            let t = resp.text().unwrap_or_default();
            bail!(
                "上传 {remote_path} 返回 {status}：{}",
                t.chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }

    /// DELETE 删除远端文件（镜像上传用）。404 视为已不存在（成功）。
    pub fn delete(&self, remote_path: &str, cancel: &AtomicBool) -> Result<()> {
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .request(Self::dav_method("DELETE"), self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .build()
                    .expect("构造 DELETE 请求失败")
            },
            &format!("删除远端：{remote_path}"),
            cancel,
        )?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NOT_FOUND) {
            let t = resp.text().unwrap_or_default();
            bail!(
                "删除远端 {remote_path} 返回 {status}：{}",
                t.chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }

    /// 执行一次请求；429/503 限流**不限次**耐心退避（v0.44.12：45s 起步、每次 +45s、封顶
    /// 300s，尊重 Retry-After；429 永不记为文件错误——配额窗口滑过后自愈），同时全局
    /// 自适应降速（见 bump_pace），并把等待原因通知 UI。网络抖动按 5s/10s 重试（最多 3 次）。
    /// build 每次调用重建请求（重试语义）。
    fn send_with_retry<F>(
        &self,
        build: &F,
        what: &str,
        cancel: &AtomicBool,
    ) -> Result<reqwest::blocking::Response>
    where
        F: Fn() -> reqwest::blocking::Request,
    {
        let mut paused = 0u32; // 限流退避次数
        let mut net_fail = 0u32; // 网络错误次数
        loop {
            if cancel.load(Ordering::SeqCst) {
                bail!("已取消");
            }
            self.throttle(cancel)?;
            if let Ok(mut l) = self.last_req.lock() {
                *l = Instant::now();
            }
            match self.http.execute(build()) {
                Ok(resp) => {
                    let s = resp.status();
                    if s == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || s == reqwest::StatusCode::SERVICE_UNAVAILABLE
                    {
                        paused += 1;
                        self.bump_pace();
                        let ra = resp
                            .headers()
                            .get(reqwest::header::RETRY_AFTER)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.parse::<u64>().ok());
                        let secs = ra.unwrap_or((45 * paused as u64).min(300)).clamp(5, 1800);
                        self.notify_throttled(format!(
                            "坚果云限流（HTTP {s}，免费版约 600 请求/30 分钟），{secs} 秒后自动重试；已自动降速，耐心等待即可"
                        ));
                        // 分片睡眠（500ms 一片）：既响应取消，也不阻塞线程级取消标记
                        for _ in 0..secs * 2 {
                            if cancel.load(Ordering::SeqCst) {
                                bail!("已取消");
                            }
                            std::thread::sleep(Duration::from_millis(500));
                        }
                        continue;
                    }
                    if s.is_success() {
                        self.decay_pace();
                    }
                    return Ok(resp);
                }
                Err(e) => {
                    net_fail += 1;
                    if net_fail >= 3 {
                        return Err(e).with_context(|| format!("{what}（网络错误，已重试 2 次）"));
                    }
                    for _ in 0..(5 * net_fail) * 2 {
                        if cancel.load(Ordering::SeqCst) {
                            bail!("已取消");
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        }
    }

    /// 单级 MKCOL（已存在返回 405/409 视为成功）。
    fn mkcol_one(&self, dir: &str, cancel: &AtomicBool) -> Result<()> {
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .request(Self::dav_method("MKCOL"), self.url(dir))
                    .header("Authorization", &self.auth)
                    .build()
                    .expect("构造 MKCOL 请求失败")
            },
            &format!("创建远端目录：{dir}"),
            cancel,
        )?;
        let status = resp.status();
        // 405 = 目录已存在；409 AncestorsNotFound = 坚果云对创建失败/祖先缺失的方言，
        // 这里容忍（后续 PUT/PROPFIND 会暴露真实问题），其余状态才报错
        if !(status.is_success()
            || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
            || status == reqwest::StatusCode::CONFLICT)
        {
            let t = resp.text().unwrap_or_default();
            bail!(
                "创建远端目录 {dir} 返回 {status}{}：{}",
                status_hint(status),
                t.chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }

    /// 逐级 MKCOL 确保远端目录存在（已存在返回 405，忽略）。
    fn mkcol_all(&self, remote_dir: &str, cancel: &AtomicBool) -> Result<()> {
        if remote_dir.is_empty() {
            return Ok(());
        }
        let parts: Vec<&str> = remote_dir.split('/').filter(|s| !s.is_empty()).collect();
        let mut cur = String::new();
        for p in parts {
            cur.push('/');
            cur.push_str(p);
            self.mkcol_one(&cur, cancel)?;
        }
        Ok(())
    }

    /// 读取远端清单。404/410 → None（清单不存在）；内容损坏也按 None 处理
    /// （调用方会退化为全量列举并回写新清单，自愈）。
    pub fn get_manifest(
        &self,
        remote_root: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<RemoteManifest>> {
        let path = format!("{remote_root}/{MANIFEST_REL}");
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .get(self.url(&path))
                    .header("Authorization", &self.auth)
                    .build()
                    .expect("构造 GET 请求失败")
            },
            &format!("读取远端清单：{path}"),
            cancel,
        )?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
            return Ok(None);
        }
        if !status.is_success() {
            bail!(
                "读取远端清单失败（{path}）返回 {status}{}",
                status_hint(status)
            );
        }
        let text = resp.text().context("读取远端清单内容失败")?;
        Ok(serde_json::from_str(&text).ok())
    }

    /// 回写远端清单（上传 `.qv-sync/manifest.json`）。
    pub fn put_manifest(
        &self,
        remote_root: &str,
        files: &[FileMeta],
        cancel: &AtomicBool,
    ) -> Result<()> {
        let dir = format!("{remote_root}/.qv-sync");
        self.mkcol_all(&dir, cancel)?;
        let manifest = RemoteManifest {
            version: 1,
            written_at: chrono::Utc::now().timestamp(),
            files: files.iter().cloned().map(|m| (m.rel.clone(), m)).collect(),
        };
        let json = serde_json::to_string(&manifest).context("序列化远端清单失败")?;
        let path = format!("{dir}/{MANIFEST_NAME}");
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .request(Self::dav_method("PUT"), self.url(&path))
                    .header("Authorization", &self.auth)
                    .body(json.clone())
                    .build()
                    .expect("构造 PUT 请求失败")
            },
            &format!("回写远端清单：{path}"),
            cancel,
        )?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NO_CONTENT) {
            bail!("回写远端清单返回 {status}{}", status_hint(status));
        }
        Ok(())
    }

    /// GET 一个远端文本文件；404/410 返回 None。
    fn get_optional_text(&self, remote_path: &str, cancel: &AtomicBool) -> Result<Option<String>> {
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .get(self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .build()
                    .expect("构造 GET 请求失败")
            },
            &format!("读取远端文件：{remote_path}"),
            cancel,
        )?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
            return Ok(None);
        }
        if !status.is_success() {
            bail!(
                "读取远端文件失败（{remote_path}）返回 {status}{}",
                status_hint(status)
            );
        }
        Ok(Some(resp.text().context("读取远端文件内容失败")?))
    }

    /// PUT 一个远端文本文件；自动确保父目录存在。
    fn put_text(&self, remote_path: &str, body: &str, cancel: &AtomicBool) -> Result<()> {
        if let Some((parent, _)) = remote_path.rsplit_once('/') {
            self.mkcol_all(parent, cancel)?;
        }
        let resp = self.send_with_retry(
            &|| {
                self.http
                    .request(Self::dav_method("PUT"), self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .body(body.to_string())
                    .build()
                    .expect("构造 PUT 请求失败")
            },
            &format!("写入远端文件：{remote_path}"),
            cancel,
        )?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NO_CONTENT) {
            let t = resp.text().unwrap_or_default();
            bail!(
                "写入远端文件 {remote_path} 返回 {status}：{}",
                t.chars().take(200).collect::<String>()
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsSyncReport {
    /// "uploaded" | "downloaded" | "unchanged"
    pub action: String,
    pub remote_path: String,
    pub local_updated_at: i64,
    pub remote_updated_at: i64,
}

/// 远端共享设置路径：<远程目录>/_qv_app/settings.json。
pub fn app_settings_remote_path(cfg: &WebDavConfig) -> String {
    let base = norm_remote_dir_for(&cfg.remote_dir, &cfg.server_url);
    if base.is_empty() {
        format!("/{APP_SETTINGS_DIR}/{APP_SETTINGS_FILE}")
    } else {
        format!("{base}/{APP_SETTINGS_DIR}/{APP_SETTINGS_FILE}")
    }
}

/// 从远端拉取应用设置并覆盖本地（显式操作，不做时间比较）。
/// 只覆盖可同步字段，WebDAV 凭据、OCR 本机路径等设备专属字段保持不变；
/// 落盘时沿用远端的 updated_at，避免下次上传产生无意义的旧时间戳。
pub fn pull_app_settings(
    cfg: &WebDavConfig,
    local: &mut crate::vault::AppSettings,
    cancel: &AtomicBool,
) -> Result<SettingsSyncReport> {
    let client = DavClient::new(cfg)?;
    let remote_path = app_settings_remote_path(cfg);
    let remote_text = client
        .get_optional_text(&remote_path, cancel)?
        .with_context(|| format!("远端还没有设置文件（{remote_path}），请先在一端上传设置"))?;
    let remote_view: crate::vault::SyncableSettings = serde_json::from_str(&remote_text)
        .with_context(|| format!("远端设置文件损坏（{remote_path}）"))?;
    if remote_view.schema_version > 1 {
        bail!(
            "远端设置版本过新（schema_version={}），请升级本应用后再拉取",
            remote_view.schema_version
        );
    }
    crate::vault::apply_syncable_settings(local, &remote_view);
    crate::vault::save_settings_at(local, remote_view.updated_at)?;
    Ok(SettingsSyncReport {
        action: "downloaded".into(),
        remote_path,
        local_updated_at: remote_view.updated_at,
        remote_updated_at: remote_view.updated_at,
    })
}

/// 把本地应用设置上传到远端并覆盖远端文件（显式操作，不做时间比较）。
pub fn push_app_settings(
    cfg: &WebDavConfig,
    local: &crate::vault::AppSettings,
    cancel: &AtomicBool,
) -> Result<SettingsSyncReport> {
    let client = DavClient::new(cfg)?;
    let remote_path = app_settings_remote_path(cfg);
    let view = crate::vault::SyncableSettings::from_settings(local);
    client.put_text(
        &remote_path,
        &serde_json::to_string_pretty(&view).context("序列化本地设置失败")?,
        cancel,
    )?;
    Ok(SettingsSyncReport {
        action: "uploaded".into(),
        remote_path,
        local_updated_at: view.updated_at,
        remote_updated_at: view.updated_at,
    })
}

/// 从 dir 向上到远端根，收集 ensured 中缺失的目录，返回**创建顺序**（先父后子）。
/// 遇到已确认的祖先即停。纯函数，便于单测。
fn missing_dir_chain(dir: &str, ensured: &HashSet<String>) -> Vec<String> {
    let mut chain: Vec<String> = Vec::new();
    let mut cur = dir.trim_end_matches('/');
    while !cur.is_empty() && !ensured.contains(cur) {
        chain.push(cur.to_string());
        cur = cur.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
    }
    chain.reverse();
    chain
}

/// 常见状态码的中文提示尾巴（拼在「返回 401」后面）。
fn status_hint(status: reqwest::StatusCode) -> &'static str {
    match status {
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN => {
            "：认证失败，请检查用户名和（应用）密码——坚果云要用「第三方应用密码」，不是登录密码"
        }
        reqwest::StatusCode::NOT_FOUND => "：路径不存在，坚果云地址应为 https://dav.jianguoyun.com/dav",
        reqwest::StatusCode::GONE => {
            "：坚果云对不存在的目录常返回 410 Gone（将按空目录自动创建）；频繁出现请检查地址是否带 /dav"
        }
        reqwest::StatusCode::TOO_MANY_REQUESTS => "：请求过于频繁（坚果云免费版 600 次/30 分钟），请稍后再同步",
        reqwest::StatusCode::CONFLICT => "：坚果云 AncestorsNotFound——远端目录或其父目录不存在（将自动创建）；若反复出现请检查远程目录是否多填了 /dav 前缀",
        _ => "",
    }
}

/// 去掉 remote 根前缀得到 rel；不匹配返回 None。
/// href 是否指向 remote_dir 自身。两种路径体系都要认：
/// 不带前缀的 remote_dir（/QuestionVault/MA）与带服务器地址 path 前缀的
/// canonical_dir（/dav/QuestionVault/MA），允许末尾斜杠差异；空 href 视为自身垃圾条目。
fn is_self_href(href: &str, remote_dir: &str, canonical_dir: &str) -> bool {
    let h = href.trim_end_matches('/');
    h.is_empty()
        || h == remote_dir.trim_end_matches('/')
        || h == canonical_dir.trim_end_matches('/')
}

fn strip_root(href: &str, remote_root: &str) -> Option<String> {
    let h = href.trim_end_matches('/');
    let root = remote_root.trim_end_matches('/');
    // href 可能是带 origin 的绝对 URL：去掉 scheme://host，只留 path 部分
    let h_path = match h.find("://") {
        Some(i) => {
            let rest = &h[i + 3..];
            match rest.find('/') {
                Some(j) => rest[j..].to_string(),
                None => String::new(),
            }
        }
        None => h.to_string(),
    };
    let h_path = h_path.trim_end_matches('/').to_string();
    if root.is_empty() {
        return Some(h_path.trim_start_matches('/').to_string());
    }
    h_path
        .strip_prefix(root)
        .map(|s| s.trim_start_matches('/').to_string())
        .filter(|s| !s.is_empty())
}

fn entries_to_files(entries: Vec<DavEntry>, remote_root: &str) -> Vec<FileMeta> {
    let mut out = Vec::new();
    for e in entries {
        if e.is_dir {
            continue;
        }
        let Some(rel) = strip_root(&e.href, remote_root) else {
            continue;
        };
        let mtime = httpdate::parse_http_date(&e.mtime_str)
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out.push(FileMeta {
            rel,
            size: e.size,
            mtime,
        });
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

// ---------------------------------------------------------------------------
// PROPFIND multistatus XML 解析
// ---------------------------------------------------------------------------

fn parse_multistatus(xml: &str) -> Vec<DavEntry> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut entries: Vec<DavEntry> = Vec::new();
    let mut cur: Option<DavEntry> = None;
    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    loop {
        let ev = match reader.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => break,
        };
        match ev {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_vec();
                if name == b"response" {
                    cur = Some(DavEntry {
                        href: String::new(),
                        size: 0,
                        mtime_str: String::new(),
                        is_dir: false,
                    });
                }
                if name == b"collection" {
                    if let Some(c) = cur.as_mut() {
                        c.is_dir = true;
                    }
                }
                stack.push(String::from_utf8_lossy(&name).into_owned());
            }
            Event::Empty(e) => {
                if e.local_name().as_ref() == b"collection" {
                    if let Some(c) = cur.as_mut() {
                        c.is_dir = true;
                    }
                }
            }
            Event::End(e) => {
                if e.local_name().as_ref() == b"response" {
                    if let Some(c) = cur.take() {
                        if !c.href.is_empty() {
                            entries.push(DavEntry {
                                href: decode_path(&c.href),
                                ..c
                            });
                        }
                    }
                }
                stack.pop();
            }
            Event::Text(t) => {
                if let Some(top) = stack.last() {
                    let text: std::borrow::Cow<'_, str> = t
                        .unescape()
                        .unwrap_or_else(|_| String::from_utf8_lossy(t.as_ref()));
                    match top.as_str() {
                        "href" => {
                            if let Some(c) = cur.as_mut() {
                                c.href = text.into_owned();
                            }
                        }
                        "getcontentlength" => {
                            if let Some(c) = cur.as_mut() {
                                c.size = text.trim().parse().unwrap_or(0);
                            }
                        }
                        "getlastmodified" => {
                            if let Some(c) = cur.as_mut() {
                                c.mtime_str = text.into_owned();
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    entries
}

// ---------------------------------------------------------------------------
// 同步主流程
// ---------------------------------------------------------------------------

fn state_path(vault_root: &Path) -> PathBuf {
    vault_root.join(".qb/sync_state.json")
}

fn load_state(vault_root: &Path) -> SyncState {
    fs::read_to_string(state_path(vault_root))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// v0.44.17：追加一行同步日志（.qb/sync.log，JSON 行）——每次同步的实际对比数字落盘，
/// 「标记已传却远端缺失」等争议场景凭日志定性；超过 256KB 时保留尾部 128KB。
fn append_sync_log(
    vault_root: &Path,
    full_check: bool,
    local_count: usize,
    remote_count: usize,
    report: &SyncReport,
    diag: Option<&ListingDiag>,
) {
    let mut line = serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "full_check": full_check,
        "local": local_count,
        "remote": remote_count,
        "uploaded": report.uploaded,
        "downloaded": report.downloaded,
        "unchanged": report.unchanged,
        "trusted_reuploaded": report.trusted_reuploaded,
        "heal_capped": report.heal_capped,
        "heal_remaining": report.heal_remaining,
        "conflicts": report.conflicts.len(),
        "errors": report.errors.len(),
        // v0.45.1：错误明细（前 5 条）——sync.log 里只看得到数量不知道是谁坏了
        "errors_detail": report.errors.iter().take(5).collect::<Vec<_>>(),
    });
    if let Some(d) = diag {
        line["diag"] = serde_json::json!({
            "raw": d.raw_entries,
            "status": d.first_status,
            "infinity": d.used_infinity,
            "hrefs": d.sample_hrefs,
        });
    }
    let path = vault_root.join(".qb").join("sync.log");
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
    if let Ok(md) = fs::metadata(&path) {
        if md.len() > 256 * 1024 {
            if let Ok(content) = fs::read_to_string(&path) {
                let tail = &content[content.len().saturating_sub(128 * 1024)..];
                let _ = fs::write(&path, tail);
            }
        }
    }
}

fn save_state(vault_root: &Path, state: &SyncState) -> Result<()> {
    let p = state_path(vault_root);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).ok();
    }
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
    fs::rename(&tmp, &p).ok();
    Ok(())
}

/// 测试 WebDAV 连接：先探测服务器地址本身（网络/认证/WebDAV 支持），
/// 再探测远程目录是否存在。不修改任何数据。
pub fn test_connection(cfg: &WebDavConfig) -> DavTestResult {
    // 短超时：测试连接只探测状态码，15s 足够；同步传输才用 60s
    let client = match DavClient::new_with_timeout(cfg, 15) {
        Ok(c) => c,
        Err(e) => {
            return DavTestResult {
                ok: false,
                message: format!("配置无效：{e:#}"),
            }
        }
    };
    // 第一步：服务器地址本身（PROPFIND Depth:0 于 server_url）
    let root_status = match client.probe("", "0") {
        Ok(s) => s,
        Err(e) => {
            return DavTestResult {
                ok: false,
                message: format!("无法连接服务器：{e:#}"),
            }
        }
    };
    match root_status {
        s if s == reqwest::StatusCode::MULTI_STATUS || s.is_success() => {}
        s @ (reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN) => {
            return DavTestResult {
                ok: false,
                message: format!(
                    "认证失败（{s}）：请检查用户名和（应用）密码——坚果云必须使用「第三方应用密码」，\
                     不是登录密码（网页版 → 账户信息 → 安全选项 中生成）"
                ),
            };
        }
        s @ (reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE) => {
            return DavTestResult {
                ok: false,
                message: format!(
                    "服务器地址异常（{s}）：WebDAV 地址可能不正确——坚果云应为 \
                     https://dav.jianguoyun.com/dav（注意结尾的 /dav）"
                ),
            };
        }
        s => {
            return DavTestResult {
                ok: false,
                message: format!("服务器地址异常：PROPFIND 返回 {s}{}", status_hint(s)),
            };
        }
    }
    // 第二步：远程目录
    let remote_root = norm_remote_dir_for(&cfg.remote_dir, &cfg.server_url);
    if !remote_root.is_empty() {
        match client.probe(&remote_root, "0") {
            Ok(s) if s == reqwest::StatusCode::MULTI_STATUS || s.is_success() => {}
            Ok(
                s @ (reqwest::StatusCode::NOT_FOUND
                | reqwest::StatusCode::GONE
                | reqwest::StatusCode::CONFLICT),
            ) => {
                return DavTestResult {
                    ok: true,
                    message: format!(
                        "连接成功；远程目录 {remote_root} 尚不存在（{s}），同步时将自动创建"
                    ),
                };
            }
            Ok(s) => {
                return DavTestResult {
                    ok: false,
                    message: format!(
                        "远程目录探测失败：PROPFIND {remote_root} 返回 {s}{}",
                        status_hint(s)
                    ),
                };
            }
            Err(e) => {
                return DavTestResult {
                    ok: false,
                    message: format!("远程目录探测出错：{e:#}"),
                }
            }
        }
    }
    DavTestResult {
        ok: true,
        message: "连接成功".into(),
    }
}

/// 同步状态（打开题库时检查一次；顶栏同步按钮据此切换图标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncStatus {
    /// 与远端一致
    Synced,
    /// 有文件待上传/下载（或远端清单缺失、无法判断，一律按待同步处理）
    Pending,
    /// WebDAV 未配置（服务器/用户名/密码任一为空）
    Unconfigured,
    /// 检查失败（网络/服务器错误）
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatusResult {
    pub state: SyncStatus,
    pub uploads: usize,
    pub downloads: usize,
    pub message: String,
    /// 依据构成（v0.44.10 透明度）：远端清单文件总数
    #[serde(default)]
    pub remote_count: usize,
    /// 其中凭本地信任指纹判为"已上传"的数量（>0 时悬停提示显示，建议依赖每日自动校验兜底）
    #[serde(default)]
    pub trusted: usize,
}

impl SyncStatusResult {
    fn msg(state: SyncStatus, message: impl Into<String>) -> Self {
        SyncStatusResult {
            state,
            uploads: 0,
            downloads: 0,
            message: message.into(),
            remote_count: 0,
            trusted: 0,
        }
    }
}

/// 轻量检查本库与远端的同步情况（打开题库时调用）：1 次 GET 清单 + 本地遍历 +
/// build_plan 三方比对。清单缺失时不做全量列举（避免每次打开都扫远端），
/// 按「有待同步」处理（首次使用/清单被清的场景正好需要同步）。
pub fn sync_status(vault_root: &Path, cfg: &WebDavConfig) -> SyncStatusResult {
    if cfg.server_url.trim().is_empty()
        || cfg.username.trim().is_empty()
        || cfg.password.trim().is_empty()
    {
        return SyncStatusResult::msg(SyncStatus::Unconfigured, "尚未配置 WebDAV（设置 → 同步）");
    }
    // 短超时：状态检查只读清单，10s 内必须有结果——拿不到就按 Error 显示，
    // 绝不让打开题库被网络拖住（调用方已不在主线程，但 UI 也在等这个状态）。
    let client = match DavClient::new_with_timeout(cfg, 10) {
        Ok(c) => c,
        Err(e) => return SyncStatusResult::msg(SyncStatus::Error, format!("配置无效：{e:#}")),
    };
    let remote_root = vault_remote_root(cfg, vault_root);
    let sync_git = cfg.sync_git_dir.unwrap_or(false);
    let local = match walk_local(vault_root, sync_git) {
        Ok(l) => l,
        Err(e) => {
            return SyncStatusResult::msg(SyncStatus::Error, format!("读取本地题库失败：{e:#}"))
        }
    };
    let mut remote_files: Vec<FileMeta> =
        match client.get_manifest(&remote_root, &AtomicBool::new(false)) {
            Ok(Some(m)) => m.files.into_values().collect(),
            // 清单缺失 = 远端从未同步过或清单被清：不扫远端，按待同步处理
            Ok(None) => Vec::new(),
            Err(e) => {
                return SyncStatusResult::msg(SyncStatus::Error, format!("读取远端清单失败：{e:#}"))
            }
        };
    remote_files.retain(|f| {
        f.rel != ".qb"
            && !f.rel.starts_with(".qb/")
            && (sync_git || (f.rel != ".git" && !f.rel.starts_with(".git/")))
            && !f.rel.starts_with(".qv-sync/")
    });
    let mut state = load_state(vault_root);
    // 远端根变化（换远程目录/换库后指纹曾整体作废）时，旧指纹不可用于信任判定
    if state.remote_root != remote_root {
        state.entries.clear();
    }
    let plan = build_plan(&local, &remote_files, &state);
    if plan.uploads.is_empty() && plan.downloads.is_empty() && plan.conflicts.is_empty() {
        SyncStatusResult {
            state: SyncStatus::Synced,
            uploads: 0,
            downloads: 0,
            message: if remote_files.is_empty() && local.is_empty() {
                "本地与远端均为空".into()
            } else {
                "与远端一致".into()
            },
            remote_count: remote_files.len(),
            trusted: plan.trusted,
        }
    } else {
        SyncStatusResult {
            state: SyncStatus::Pending,
            uploads: plan.uploads.len(),
            downloads: plan.downloads.len(),
            message: format!(
                "待上传 {} 个、待下载 {} 个文件",
                plan.uploads.len(),
                plan.downloads.len()
            ),
            remote_count: remote_files.len(),
            trusted: plan.trusted,
        }
    }
}

/// 自动收敛判据（v0.44.10）：上次全量校验距今 ≥24h，或从未校验过 → 该做一次了。
pub fn should_auto_full_check(vault_root: &Path) -> bool {
    const DAY_SECS: i64 = 24 * 3600;
    let ts = load_state(vault_root).last_full_check;
    ts == 0 || chrono::Utc::now().timestamp() - ts >= DAY_SECS
}

/// 镜像方向（Push/Pull）的执行前预览：只读清单 + 本地遍历，不传输不删除。
/// 供 UI 在确认框里显示「将删除 N 个文件」，并提前告知 50% 防误删阈值是否会中止。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MirrorPreview {
    pub uploads: usize,
    pub downloads: usize,
    pub deletes_remote: usize,
    pub deletes_local: usize,
    pub unchanged: usize,
    pub local_count: usize,
    pub remote_count: usize,
    /// 删除数超过对侧总数一半 → 执行时会被防误删阈值中止
    pub blocked: bool,
}

pub fn mirror_preview(
    vault_root: &Path,
    cfg: &WebDavConfig,
    dir: SyncDirection,
) -> Result<MirrorPreview> {
    if dir == SyncDirection::Merge {
        bail!("双向合并无需镜像预览");
    }
    let client = DavClient::new_with_timeout(cfg, 10)?;
    let remote_root = vault_remote_root(cfg, vault_root);
    let sync_git = cfg.sync_git_dir.unwrap_or(false);
    let local = walk_local(vault_root, sync_git)?;
    let mut remote: Vec<FileMeta> = client
        .get_manifest(&remote_root, &AtomicBool::new(false))?
        .map(|m| m.files.into_values().collect())
        .unwrap_or_default();
    remote.retain(|f| {
        f.rel != ".qb"
            && !f.rel.starts_with(".qb/")
            && (sync_git || (f.rel != ".git" && !f.rel.starts_with(".git/")))
            && !f.rel.starts_with(".qv-sync/")
    });
    let plan = build_mirror_plan(&local, &remote, dir);
    let blocked = (dir == SyncDirection::Push
        && !plan.deletes_remote.is_empty()
        && plan.deletes_remote.len() * 2 > remote.len())
        || (dir == SyncDirection::Pull
            && !plan.deletes_local.is_empty()
            && plan.deletes_local.len() * 2 > local.len());
    Ok(MirrorPreview {
        uploads: plan.uploads.len(),
        downloads: plan.downloads.len(),
        deletes_remote: plan.deletes_remote.len(),
        deletes_local: plan.deletes_local.len(),
        unchanged: plan.unchanged,
        local_count: local.len(),
        remote_count: remote.len(),
        blocked,
    })
}

/// 执行一次完整同步（后台线程里跑；cancel 置位时在文件粒度中断）。
/// progress(phase, done, total, path)。
/// full_check = true 时忽略远端清单、做一次全量 PROPFIND 校验（慢、请求量大，按需使用）。
pub fn run_sync(
    vault_root: &Path,
    cfg: &WebDavConfig,
    full_check: bool,
    direction: SyncDirection,
    cancel: &AtomicBool,
    progress: &mut (dyn FnMut(&str, usize, usize, &str) + Send),
    notice: Option<Arc<dyn Fn(String) + Send + Sync>>,
    // v0.44.17：补传上限（每日自动校验传 Some(100)，手动同步传 None）。
    // 「标记已传却远端缺失」的病理场景（历史配置错误期上传等）可能静默触发
    // 上千个重传——超限则只补一部分并明确报告，由用户决定手动继续。
    max_heal: Option<usize>,
) -> Result<SyncReport> {
    let client = DavClient::new(cfg)?;
    if let Some(n) = notice {
        client.set_notice(n);
    }
    // v0.44.5 每库一个远端子文件夹：远程目录/<vault 文件夹名>
    let remote_root = vault_remote_root(cfg, vault_root);
    let sync_git = cfg.sync_git_dir.unwrap_or(false);

    // 0. 确保远端根目录存在（幂等；坚果云对已存在目录返回 405/409，忽略）
    client.mkcol_all(&remote_root, cancel)?;

    // 1. 远端视图：默认读清单（1 次 GET）；清单缺失/损坏或要求全量校验时退化为
    //    全量 PROPFIND 遍历并把结果回写为清单（一次性成本）。
    let mut listing_diag = ListingDiag::default();
    let mut scan_remote = |cancel: &AtomicBool,
                           progress: &mut dyn FnMut(&str, usize, usize, &str)|
     -> Result<Vec<FileMeta>> {
        let files = client.list_all(
            &remote_root,
            cancel,
            &mut |ph, done, total| progress(ph, done, total, ""),
            &mut listing_diag,
        )?;
        client.put_manifest(&remote_root, &files, cancel)?;
        Ok(files)
    };
    // v0.45.1：全量校验前的「旁证」——另取一次清单（1 次 GET）。
    // 清单显示远端有文件而真实列举为空 = 列举通路故障（服务器方言/编码等），
    // 此时「远端全缺」的结论不可信，按它补传会把整库反复重传（2026-12-03 实锤）。
    let manifest_evidence: usize = if full_check {
        match client.get_manifest(&remote_root, &AtomicBool::new(false)) {
            Ok(Some(m)) => m.files.len(),
            _ => 0,
        }
    } else {
        0
    };
    let mut remote_files: Vec<FileMeta> = if full_check {
        progress("扫描远端", 0, 0, "（全量校验，请求量大，请耐心）");
        scan_remote(cancel, progress)?
    } else {
        match client.get_manifest(&remote_root, cancel)? {
            Some(m) => m.files.into_values().collect(),
            None => scan_remote(cancel, progress)?,
        }
    };
    // 防御：远端不应出现 .qb/.git（除非用户用网盘客户端绕过引擎同步过）；
    // 清单自身（.qv-sync）也不进入文件视图。
    remote_files.retain(|f| {
        f.rel != ".qb"
            && !f.rel.starts_with(".qb/")
            && (sync_git || (f.rel != ".git" && !f.rel.starts_with(".git/")))
            && !f.rel.starts_with(".qv-sync/")
    });

    // 2. 本地清单
    let local_files = walk_local(vault_root, sync_git)?;
    if cancel.load(Ordering::SeqCst) {
        bail!("已取消");
    }

    // v0.45.1：「列举为空 × 清单非空」矛盾守卫——中止并留诊断，绝不整库误传。
    if full_check && remote_files.is_empty() && manifest_evidence > 0 {
        let msg = format!(
            "远端全量列举结果为空，但远端清单显示 {manifest_evidence} 个文件——两者矛盾，列举通路异常（服务器方言或目录配置问题）。已中止本次同步以避免整库误传。请把 .qb/sync.log 尾部发给开发者定性。"
        );
        let mut rep = SyncReport::default();
        rep.errors.push(msg.clone());
        append_sync_log(
            vault_root,
            full_check,
            local_files.len(),
            remote_files.len(),
            &rep,
            Some(&listing_diag),
        );
        bail!("{msg}");
    }

    // 3. 计划
    let mut state = load_state(vault_root);
    if state.remote_root != remote_root {
        state.entries.clear();
        state.remote_root = remote_root.clone();
    }
    // full_check（真实列举远端）时禁用续传信任：远端被外力删除的文件必须重新上传，
    // 否则信任分支会把它们判成"已传"而永远补不回来（v0.44.10 自动校验的修复力所在）。
    // 镜像方向（Push/Pull）不读基线：以单侧为准，多出的文件直接删除。
    let mut plan = if direction == SyncDirection::Merge {
        build_plan_with(&local_files, &remote_files, &state, !full_check)
    } else {
        build_mirror_plan(&local_files, &remote_files, direction)
    };
    // 防误删：镜像删除超过对侧文件总数的一半时中止，让用户先核对（固定 50% 阈值）。
    if direction == SyncDirection::Push
        && !plan.deletes_remote.is_empty()
        && plan.deletes_remote.len() * 2 > remote_files.len()
    {
        bail!(
            "以本地为准将删除远端 {} 个文件（远端共 {} 个，超过 50%），已中止。请先核对两侧内容或改用双向合并。",
            plan.deletes_remote.len(),
            remote_files.len()
        );
    }
    if direction == SyncDirection::Pull
        && !plan.deletes_local.is_empty()
        && plan.deletes_local.len() * 2 > local_files.len()
    {
        bail!(
            "以远端为准将删除本地 {} 个文件（本地共 {} 个，超过 50%），已中止。请先核对两侧内容或改用双向合并。",
            plan.deletes_local.len(),
            local_files.len()
        );
    }
    // v0.44.17：标注「此前标记已传（上传口径指纹）却待重传」的数量 + 自动校验补传上限
    let trusted_reuploaded = if direction == SyncDirection::Merge {
        plan.uploads
            .iter()
            .filter(|rel| {
                state
                    .entries
                    .get(*rel)
                    .map(|e| e.remote_mtime == e.local_mtime && e.remote_size == e.local_size)
                    .unwrap_or(false)
            })
            .count()
    } else {
        0
    };
    let mut heal_capped = false;
    let mut heal_remaining = 0usize;
    if direction == SyncDirection::Merge {
        if let Some(cap) = max_heal {
            if plan.uploads.len() > cap {
                heal_capped = true;
                heal_remaining = plan.uploads.len() - cap;
                plan.uploads.truncate(cap);
            }
        }
    }
    let total = plan.uploads.len()
        + plan.downloads.len()
        + plan.conflicts.len()
        + plan.deletes_remote.len()
        + plan.deletes_local.len();
    let report = SyncReport {
        unchanged: plan.unchanged,
        trusted_reuploaded,
        heal_capped,
        heal_remaining,
        ..Default::default()
    };
    // v0.44.11 透明度：全量校验先播报真实对比数字，再开始传输——
    // 「只传真正不同的部分」由此可眼见（远端实际 N 个，待传输 M 个）。
    if full_check {
        // 标记已传却待重传 >0 = 历史遗留异常（配置错误期上传等），必须让用户看见
        let detail = if trusted_reuploaded > 0 {
            format!(
                "；⚠ {} 个此前标记为已传的文件在远端缺失{}",
                trusted_reuploaded,
                if heal_capped {
                    format!(
                        "，本次先补 {} 个，剩 {} 个请手动继续",
                        plan.uploads.len(),
                        heal_remaining
                    )
                } else {
                    String::new()
                }
            )
        } else {
            String::new()
        };
        progress(
            "全量校验",
            0,
            total,
            &format!(
                "远端实际 {} 个文件，与本地比对后待传输 {} 个{}",
                remote_files.len(),
                total,
                detail
            ),
        );
    } else {
        progress("同步", 0, total, "");
    }

    // 4. 执行：3 个并行 worker，单文件失败不中断。
    //    v0.44.6 增量续传：每成功一个文件立即把指纹写进 view/entries——
    //    本地指纹每 25 个文件节流落盘、远端清单每 200 个文件回写一次；
    //    中途失败/杀进程后，下次同步凭这些断点记录跳过已完成文件。
    #[derive(Clone, Copy)]
    enum OpKind {
        Up,
        Down,
        Conflict,
        DeleteRemote,
        DeleteLocal,
    }
    let mut ops: Vec<(OpKind, String)> = Vec::with_capacity(total);
    ops.extend(plan.uploads.iter().map(|r| (OpKind::Up, r.clone())));
    ops.extend(plan.downloads.iter().map(|r| (OpKind::Down, r.clone())));
    ops.extend(plan.conflicts.iter().map(|r| (OpKind::Conflict, r.clone())));
    ops.extend(
        plan.deletes_remote
            .iter()
            .map(|r| (OpKind::DeleteRemote, r.clone())),
    );
    ops.extend(
        plan.deletes_local
            .iter()
            .map(|r| (OpKind::DeleteLocal, r.clone())),
    );

    let local_map: BTreeMap<String, FileMeta> = local_files
        .iter()
        .cloned()
        .map(|m| (m.rel.clone(), m))
        .collect();
    let remote_map: BTreeMap<String, FileMeta> = remote_files
        .iter()
        .cloned()
        .map(|m| (m.rel.clone(), m))
        .collect();

    // 远端「已确认存在」的目录：远端根 + 远端清单里所有文件的父目录链。
    // 上传时据此跳过已存在目录的 MKCOL（万题库从每文件 6-7 请求降到 1 请求）。
    let mut ensured_seed: HashSet<String> = HashSet::new();
    ensured_seed.insert(remote_root.clone());
    for m in &remote_files {
        let mut p = m.rel.as_str();
        while let Some((d, _)) = p.rsplit_once('/') {
            ensured_seed.insert(format!("{remote_root}/{d}"));
            p = d;
        }
    }

    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();

    struct Shared<'a> {
        client: &'a DavClient,
        vault_root: &'a Path,
        remote_root: &'a str,
        cancel: &'a AtomicBool,
        ts: &'a str,
        total: usize,
        ensured: Mutex<HashSet<String>>,
        view: Mutex<BTreeMap<String, FileMeta>>,
        entries: Mutex<BTreeMap<String, SyncEntry>>,
        local_map: &'a BTreeMap<String, FileMeta>,
        remote_map: &'a BTreeMap<String, FileMeta>,
        report: Mutex<SyncReport>,
        done: AtomicUsize,
        last_full_check: i64,
        state_dirty: Mutex<usize>,
        manifest_dirty: Mutex<usize>,
        progress: Mutex<&'a mut (dyn FnMut(&str, usize, usize, &str) + Send)>,
    }

    impl<'a> Shared<'a> {
        fn emit(&self, phase: &str, done: usize, path: &str) {
            if let Ok(mut cb) = self.progress.lock() {
                cb(phase, done, self.total, path);
            }
        }
        fn record_error(&self, msg: String) {
            if let Ok(mut r) = self.report.lock() {
                r.errors.push(msg);
            }
        }
        /// 完成计数 + 进度 + 断点节流落盘（本地指纹 25 / 远端清单 200）。
        fn note_done(&self, phase: &str, rel: &str) {
            let d = self.done.fetch_add(1, Ordering::SeqCst) + 1;
            self.emit(phase, d, rel);

            let mut save_local = false;
            if let Ok(mut c) = self.state_dirty.lock() {
                *c += 1;
                if *c >= STATE_BATCH {
                    *c = 0;
                    save_local = true;
                }
            }
            if save_local {
                let st = SyncState {
                    remote_root: self.remote_root.to_string(),
                    entries: self.entries.lock().map(|e| e.clone()).unwrap_or_default(),
                    last_full_check: self.last_full_check,
                };
                if let Err(e) = save_state(self.vault_root, &st) {
                    self.record_error(format!("同步状态落盘失败（不影响续传）：{e:#}"));
                }
            }

            let mut write_manifest = false;
            if let Ok(mut c) = self.manifest_dirty.lock() {
                *c += 1;
                if *c >= MANIFEST_BATCH {
                    *c = 0;
                    write_manifest = true;
                }
            }
            if write_manifest {
                let files: Vec<FileMeta> = self
                    .view
                    .lock()
                    .map(|v| v.values().cloned().collect())
                    .unwrap_or_default();
                if let Err(e) = self
                    .client
                    .put_manifest(self.remote_root, &files, self.cancel)
                {
                    self.record_error(format!(
                        "远端清单回写失败（不影响续传，下次同步自愈）：{e:#}"
                    ));
                }
            }
        }
    }

    /// 执行单个文件操作；成功即更新 view/entries（断点续传的增量记录）。
    fn do_one(sh: &Shared, kind: OpKind, rel: &str) {
        let remote = format!("{}/{}", sh.remote_root, rel);
        match kind {
            OpKind::Up => {
                let local_path = sh.vault_root.join(rel);
                let r = sh
                    .client
                    .ensure_parent_dirs(&remote, &sh.ensured, sh.cancel)
                    .and_then(|_| sh.client.upload(&local_path, &remote, sh.cancel));
                match r {
                    Ok(()) => {
                        if let Some(l) = sh.local_map.get(rel) {
                            if let Ok(mut v) = sh.view.lock() {
                                v.insert(rel.into(), l.clone());
                            }
                            if let Ok(mut e) = sh.entries.lock() {
                                e.insert(
                                    rel.into(),
                                    SyncEntry {
                                        local_mtime: l.mtime,
                                        local_size: l.size,
                                        remote_mtime: l.mtime,
                                        remote_size: l.size,
                                    },
                                );
                            }
                        }
                        if let Ok(mut rep) = sh.report.lock() {
                            rep.uploaded += 1;
                        }
                    }
                    Err(e) => sh.record_error(format!("{rel}：{e:#}")),
                }
                sh.note_done("上传", rel);
            }
            OpKind::Down => {
                let local_path = sh.vault_root.join(rel);
                let meta = sh.remote_map.get(rel).cloned();
                let mtime = meta.as_ref().map(|m| m.mtime).unwrap_or(0);
                match sh.client.download(&remote, &local_path, mtime, sh.cancel) {
                    Ok(()) => {
                        if let Some(m) = meta {
                            // 下载后本地 mtime 已回写为远端值，双端指纹同远端元数据
                            if let Ok(mut e) = sh.entries.lock() {
                                e.insert(
                                    rel.into(),
                                    SyncEntry {
                                        local_mtime: m.mtime,
                                        local_size: m.size,
                                        remote_mtime: m.mtime,
                                        remote_size: m.size,
                                    },
                                );
                            }
                        }
                        if let Ok(mut rep) = sh.report.lock() {
                            rep.downloaded += 1;
                        }
                    }
                    Err(e) => sh.record_error(format!("{rel}：{e:#}")),
                }
                sh.note_done("下载", rel);
            }
            OpKind::Conflict => {
                // 双份保留：本地版本上传为 <rel>.qvconflict-<ts>；远端版本下载到 .qb/conflicts/<ts>/<rel>
                let local_path = sh.vault_root.join(rel);
                let rmeta = sh.remote_map.get(rel).cloned();
                let mut ok = true;
                let up_remote = format!("{remote}.qvconflict-{}", sh.ts);
                if let Err(e) = sh
                    .client
                    .ensure_parent_dirs(&up_remote, &sh.ensured, sh.cancel)
                    .and_then(|_| sh.client.upload(&local_path, &up_remote, sh.cancel))
                {
                    sh.record_error(format!("{rel} 冲突备份上传失败：{e:#}"));
                    ok = false;
                }
                let mtime = rmeta.as_ref().map(|m| m.mtime).unwrap_or(0);
                let copy_rel = format!("conflicts/{}/{rel}", sh.ts);
                if let Err(e) = sh.client.download(
                    &remote,
                    &sh.vault_root.join(".qb").join(&copy_rel),
                    mtime,
                    sh.cancel,
                ) {
                    sh.record_error(format!("{rel} 冲突副本下载失败：{e:#}"));
                    ok = false;
                }
                if ok {
                    // 双份都保留成功：指纹记为新现状（与结束重建口径一致），避免下次再判冲突
                    if let (Some(l), Some(rm)) = (sh.local_map.get(rel), rmeta.as_ref()) {
                        if let Ok(mut e) = sh.entries.lock() {
                            e.insert(
                                rel.into(),
                                SyncEntry {
                                    local_mtime: l.mtime,
                                    local_size: l.size,
                                    remote_mtime: rm.mtime,
                                    remote_size: rm.size,
                                },
                            );
                        }
                    }
                    if let Ok(mut rep) = sh.report.lock() {
                        rep.conflicts.push(rel.into());
                    }
                }
                sh.note_done("冲突处理", rel);
            }
            OpKind::DeleteRemote => {
                match sh.client.delete(&remote, sh.cancel) {
                    Ok(()) => {
                        if let Ok(mut v) = sh.view.lock() {
                            v.remove(rel);
                        }
                        if let Ok(mut e) = sh.entries.lock() {
                            e.remove(rel);
                        }
                        if let Ok(mut rep) = sh.report.lock() {
                            rep.deleted_remote += 1;
                        }
                    }
                    Err(e) => sh.record_error(format!("{rel}：{e:#}")),
                }
                sh.note_done("删除远端", rel);
            }
            OpKind::DeleteLocal => {
                // 移入 .qb/trash/<ts>/ 而非直接抹掉：镜像误判时用户还能捞回来。
                let local_path = sh.vault_root.join(rel);
                let trash_path = sh
                    .vault_root
                    .join(".qb")
                    .join("trash")
                    .join(sh.ts)
                    .join(rel);
                let r = trash_path
                    .parent()
                    .map(std::fs::create_dir_all)
                    .transpose()
                    .and_then(|_| std::fs::rename(&local_path, &trash_path));
                match r {
                    Ok(()) => {
                        if let Ok(mut e) = sh.entries.lock() {
                            e.remove(rel);
                        }
                        if let Ok(mut rep) = sh.report.lock() {
                            rep.deleted_local += 1;
                        }
                    }
                    Err(e) => sh.record_error(format!("{rel}：{e}")),
                }
                sh.note_done("删除本地", rel);
            }
        }
    }

    let sh = Shared {
        client: &client,
        vault_root,
        remote_root: &remote_root,
        cancel,
        ts: &ts,
        total,
        ensured: Mutex::new(ensured_seed),
        view: Mutex::new(
            remote_files
                .iter()
                .cloned()
                .map(|m| (m.rel.clone(), m))
                .collect(),
        ),
        entries: Mutex::new(state.entries.clone()),
        local_map: &local_map,
        remote_map: &remote_map,
        report: Mutex::new(report),
        done: AtomicUsize::new(0),
        last_full_check: state.last_full_check,
        state_dirty: Mutex::new(0),
        manifest_dirty: Mutex::new(0),
        progress: Mutex::new(progress),
    };
    if !ops.is_empty() {
        let next = AtomicUsize::new(0);
        let workers = 3.min(ops.len());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((kind, rel)) = ops.get(i) else { break };
                    if sh.cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    do_one(&sh, *kind, rel);
                });
            }
        });
        if cancel.load(Ordering::SeqCst) {
            // 取消前把已完成文件的指纹最终落盘一次（消灭 note_done 节流批次的尾差，
            // 如 236 停 → 盘上记 236 个而不是 25 的整数倍），下次同步精确续传
            let st = SyncState {
                remote_root: remote_root.clone(),
                entries: sh.entries.lock().map(|e| e.clone()).unwrap_or_default(),
                last_full_check: state.last_full_check,
            };
            if let Err(e) = save_state(vault_root, &st) {
                eprintln!("取消时同步状态落盘失败：{e:#}");
            }
            // 取消也记日志（uploaded 等字段取已完成数，便于排查"停止后续传"类问题）
            let rep = sh.report.lock().map(|r| r.clone()).unwrap_or_default();
            append_sync_log(
                vault_root,
                full_check,
                local_files.len(),
                remote_files.len(),
                &rep,
                Some(&listing_diag),
            );
            bail!("已取消");
        }
    }
    let mut report = sh.report.into_inner().unwrap_or_default();
    let view: BTreeMap<String, FileMeta> = sh.view.into_inner().unwrap_or_default();
    let inc_entries: BTreeMap<String, SyncEntry> = sh.entries.into_inner().unwrap_or_default();

    // 5. 最终重建（正常完成时）：以新鲜本地遍历为准重建指纹，并把最终远端视图回写清单。
    //    上传成功的文件以本地元数据为准（远端真实 mtime 以服务器时钟为准，
    //    但清单是本引擎的权威视图，自洽即可）；失败条目没有新指纹，下次重试（自愈）。
    {
        let fresh_local = walk_local(vault_root, sync_git)?;
        // 续传信任补登：本地有、远端视图没有、但增量指纹表明上次已成功上传且本地未再改
        // 的文件，补进远端视图——重开同步的"已信任"文件由此进入清单，一次同步彻底收敛，
        // 之后按普通不变文件维护（build_plan 的信任分支只在清单缺失时触发）。
        // full_check 时跳过：视图是真实列举结果，信任文件若真缺失已在上面被重新上传，
        // 上传失败的绝不能靠补登蒙混进清单。
        let mut view = view;
        if !full_check {
            for l in &fresh_local {
                if view.contains_key(&l.rel) {
                    continue;
                }
                if let Some(e) = inc_entries.get(&l.rel) {
                    if e.local_mtime == l.mtime
                        && e.local_size == l.size
                        && e.remote_mtime == l.mtime
                        && e.remote_size == l.size
                    {
                        view.insert(l.rel.clone(), l.clone());
                    }
                }
            }
        }
        let new_files: Vec<FileMeta> = view.values().cloned().collect();
        if let Err(e) = client.put_manifest(&remote_root, &new_files, cancel) {
            report.errors.push(format!(
                "远端清单回写失败（不影响本次同步，下次将全量校验）：{e:#}"
            ));
        }
        state.entries.clear();
        for l in &fresh_local {
            if let Some(r) = view.get(&l.rel) {
                state.entries.insert(
                    l.rel.clone(),
                    SyncEntry {
                        local_mtime: l.mtime,
                        local_size: l.size,
                        remote_mtime: r.mtime,
                        remote_size: r.size,
                    },
                );
            }
        }
        // 全量校验成功完成 → 刷新自动收敛的时间戳（每日一次判据）
        if full_check {
            state.last_full_check = chrono::Utc::now().timestamp();
        }
        if let Err(e) = save_state(vault_root, &state) {
            report
                .errors
                .push(format!("同步状态保存失败（不影响数据）：{e:#}"));
        }
    }

    // v0.44.17：同步日志（.qb/sync.log，JSON 行）——每次同步的实际对比数字落盘，
    // 「标记已传却远端缺失」等争议场景可凭日志定性，不再靠猜。
    append_sync_log(
        vault_root,
        full_check,
        local_files.len(),
        remote_files.len(),
        &report,
        Some(&listing_diag),
    );

    Ok(report)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fm(rel: &str, size: u64, mtime: i64) -> FileMeta {
        FileMeta {
            rel: rel.into(),
            size,
            mtime,
        }
    }

    #[test]
    fn encode_decode_path_roundtrip() {
        // 前导 '/' 必须保留（v0.44.1 回归：丢失它会把路径拼进主机名 → 坚果云 410）
        assert_eq!(encode_path("/QuestionVault"), "/QuestionVault");
        assert_eq!(encode_path("/"), "/");
        assert_eq!(encode_path(""), "");
        let rel = "questions/ch1/q_01/body.md";
        let enc = encode_path(rel);
        assert_eq!(enc, rel); // 纯 ASCII 不变
        let zh = "questions/第一章/题 目.md";
        let enc = encode_path(zh);
        assert!(enc.contains("%E7%AC%AC%E4%B8%80%E7%AB%A0"));
        assert_eq!(decode_path(&enc), zh);
        assert_eq!(decode_path("/dav/a%20b.md"), "/dav/a b.md");
        assert_eq!(
            decode_path(&encode_path("/QuestionVault/第一章/a b.md")),
            "/QuestionVault/第一章/a b.md"
        );
    }

    #[test]
    fn parse_multistatus_basic() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
  <D:response>
    <D:href>/dav/Q/questions/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/Q/questions/ch1/body.md</D:href>
    <D:propstat><D:prop>
      <D:getcontentlength>123</D:getcontentlength>
      <D:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT</D:getlastmodified>
      <D:resourcetype/>
    </D:prop></D:propstat>
  </D:response>
</D:multistatus>"#;
        let entries = parse_multistatus(xml);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].size, 123);
        assert_eq!(entries[1].mtime_str, "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(entries[1].href, "/dav/Q/questions/ch1/body.md");
    }

    #[test]
    fn build_plan_scenarios() {
        let mut state = SyncState {
            remote_root: "/Q".into(),
            entries: BTreeMap::new(),
            last_full_check: 0,
        };
        // 无记录：仅本地 → 上传；仅远端 → 下载；双端同刻同大小 → 不变；双端都有按 mtime 新者胜
        let local = vec![fm("a.md", 10, 100), fm("b.md", 10, 50), fm("c.md", 10, 200)];
        let remote = vec![fm("b.md", 10, 50), fm("c.md", 10, 300), fm("d.md", 5, 10)];
        let plan = build_plan(&local, &remote, &state);
        assert_eq!(plan.uploads, vec!["a.md"]);
        // c.md 无记录 → mtime 新者胜（远端 300 > 本地 200）→ 下载；d.md 仅远端 → 下载
        assert_eq!(plan.downloads, vec!["c.md", "d.md"]);
        assert_eq!(plan.unchanged, 1); // b.md
        assert_eq!(plan.conflicts.len(), 0);

        // 有记录：单向变化
        state.entries.insert(
            "a.md".into(),
            SyncEntry {
                local_mtime: 100,
                local_size: 10,
                remote_mtime: 90,
                remote_size: 10,
            },
        );
        let local2 = vec![fm("a.md", 10, 110)]; // 本地变了
        let remote2 = vec![fm("a.md", 10, 90)]; // 远端没变
        let plan = build_plan(&local2, &remote2, &state);
        assert_eq!(plan.uploads, vec!["a.md"]);

        // 有记录：双端都变 → 冲突
        let remote3 = vec![fm("a.md", 12, 95)];
        let plan = build_plan(&local2, &remote3, &state);
        assert_eq!(plan.conflicts, vec!["a.md"]);
    }

    #[test]
    fn mirror_push_uploads_and_deletes_remote_extras() {
        let local = vec![fm("a.md", 10, 100), fm("b.md", 20, 200)];
        let remote = vec![fm("a.md", 10, 100), fm("c.md", 30, 300)];
        let plan = build_mirror_plan(&local, &remote, SyncDirection::Push);
        assert_eq!(plan.uploads, vec!["b.md"]); // 本地新增 → 上传
        assert_eq!(plan.deletes_remote, vec!["c.md"]); // 远端多余（本地已删）→ 删除
        assert!(plan.downloads.is_empty());
        assert!(plan.deletes_local.is_empty());
        assert_eq!(plan.unchanged, 1); // a.md 同 size+mtime → 跳过
    }

    #[test]
    fn mirror_pull_downloads_and_deletes_local_extras() {
        let local = vec![fm("a.md", 10, 100), fm("b.md", 20, 200)];
        let remote = vec![fm("a.md", 10, 100), fm("c.md", 30, 300)];
        let plan = build_mirror_plan(&local, &remote, SyncDirection::Pull);
        assert_eq!(plan.downloads, vec!["c.md"]);
        assert_eq!(plan.deletes_local, vec!["b.md"]);
        assert!(plan.uploads.is_empty());
        assert!(plan.deletes_remote.is_empty());
        assert_eq!(plan.unchanged, 1);
    }

    #[test]
    fn mirror_changed_file_retransfers_and_merge_is_empty() {
        let local = vec![fm("a.md", 10, 200)];
        let remote = vec![fm("a.md", 10, 100)];
        // 同 size 不同 mtime → 不算相同，按方向传输
        assert_eq!(
            build_mirror_plan(&local, &remote, SyncDirection::Push).uploads,
            vec!["a.md"]
        );
        assert_eq!(
            build_mirror_plan(&local, &remote, SyncDirection::Pull).downloads,
            vec!["a.md"]
        );
        // Merge 不适用镜像计划
        let plan = build_mirror_plan(&local, &remote, SyncDirection::Merge);
        assert_eq!(plan, SyncPlan::default());
    }

    #[test]
    fn mirror_identical_sides_produce_no_ops() {
        let files = vec![fm("a.md", 10, 100), fm("b.md", 20, 200)];
        for dir in [SyncDirection::Push, SyncDirection::Pull] {
            let plan = build_mirror_plan(&files, &files, dir);
            assert!(plan.uploads.is_empty());
            assert!(plan.downloads.is_empty());
            assert!(plan.deletes_remote.is_empty());
            assert!(plan.deletes_local.is_empty());
            assert_eq!(plan.unchanged, 2);
        }
    }

    #[test]
    fn build_plan_resume_trusts_uploaded_fingerprints() {
        // v0.44.7 续传信任：远端清单缺失但本地指纹表明上次已上传成功且本地未再改 → 不重传
        let mut state = SyncState {
            remote_root: "/Q".into(),
            entries: BTreeMap::new(),
            last_full_check: 0,
        };
        let local = vec![
            fm("up.md", 10, 500),
            fm("edited.md", 10, 500),
            fm("never.md", 10, 500),
        ];
        // up.md：上传口径指纹（remote == local）→ 信任
        state.entries.insert(
            "up.md".into(),
            SyncEntry {
                local_mtime: 500,
                local_size: 10,
                remote_mtime: 500,
                remote_size: 10,
            },
        );
        // edited.md：指纹在，但本地已再改 → 不信任，重传
        state.entries.insert(
            "edited.md".into(),
            SyncEntry {
                local_mtime: 500,
                local_size: 10,
                remote_mtime: 500,
                remote_size: 10,
            },
        );
        let local = vec![
            fm("up.md", 10, 500),
            fm("edited.md", 10, 600),
            fm("never.md", 10, 500),
        ];
        let plan = build_plan(&local, &[], &state);
        assert_eq!(plan.uploads, vec!["edited.md", "never.md"]);
        assert_eq!(plan.unchanged, 1); // up.md 不重传
        assert_eq!(plan.trusted, 1);

        // v0.44.10 全量校验（trust=false）禁用信任：远端被删的文件必须重新上传
        let plan = build_plan_with(&local, &[], &state, false);
        assert_eq!(plan.uploads, vec!["edited.md", "never.md", "up.md"]);
        assert_eq!(plan.trusted, 0);
    }

    #[test]
    fn auto_full_check_gate() {
        // v0.44.10 自动收敛判据：从未校验 / 距今 ≥24h → 该做；刚校验过 → 不做
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(should_auto_full_check(root));
        let mut st = SyncState::default();
        st.last_full_check = chrono::Utc::now().timestamp();
        save_state(root, &st).unwrap();
        assert!(!should_auto_full_check(root));
        st.last_full_check = chrono::Utc::now().timestamp() - 25 * 3600;
        save_state(root, &st).unwrap();
        assert!(should_auto_full_check(root));
    }

    #[test]
    fn walk_local_excludes_qb_and_git() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("questions/ch1/q_01")).unwrap();
        fs::write(root.join("questions/ch1/q_01/body.md"), "x").unwrap();
        fs::create_dir_all(root.join(".qb")).unwrap();
        fs::write(root.join(".qb/sync_state.json"), "{}").unwrap();
        fs::create_dir_all(root.join(".git/objects")).unwrap();
        fs::write(root.join(".git/objects/x"), "y").unwrap();
        let files = walk_local(root, false).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].rel, "questions/ch1/q_01/body.md");
        let files = walk_local(root, true).unwrap();
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn remote_manifest_json_roundtrip() {
        let mut files = BTreeMap::new();
        files.insert(
            "questions/第一章/q_1/body.md".into(),
            FileMeta {
                rel: "questions/第一章/q_1/body.md".into(),
                size: 42,
                mtime: 1733100000,
            },
        );
        let m = RemoteManifest {
            version: 1,
            written_at: 1733100001,
            files,
        };
        let json = serde_json::to_string(&m).unwrap();
        let back: RemoteManifest = serde_json::from_str(&json).unwrap();
        assert_eq!(back.version, 1);
        assert_eq!(back.files.len(), 1);
        assert_eq!(back.files["questions/第一章/q_1/body.md"].size, 42);
    }

    #[test]
    fn url_composition_keeps_slashes() {
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/QuestionVault".into(),
            sync_git_dir: None,
        };
        let c = DavClient::new(&cfg).unwrap();
        // 前导 '/' 与 base 的结尾 '/' 恰好合成一个 '/'（v0.44.1 410 回归的守卫）
        assert_eq!(c.url(""), "https://dav.jianguoyun.com/dav");
        assert_eq!(
            c.url("/QuestionVault"),
            "https://dav.jianguoyun.com/dav/QuestionVault"
        );
        assert_eq!(
            c.url("/QuestionVault/第一章/a.md"),
            "https://dav.jianguoyun.com/dav/QuestionVault/%E7%AC%AC%E4%B8%80%E7%AB%A0/a.md"
        );
    }

    #[test]
    fn propfind_request_uses_collection_trailing_slash() {
        // v0.45.1 回归：坚果云对无尾斜杠的 PROPFIND 只返回目录自身（Depth:1 被当
        // Depth:0），全量列举恒为空 → 整库被误判「远端缺失」反复补传。
        // 用户 sync.log 实锤（2026-12-03）：清单 GET 正常增长、列举 remote=0。
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/QuestionVault".into(),
            sync_git_dir: None,
        };
        let c = DavClient::new(&cfg).unwrap();
        // 无斜杠输入 → 补斜杠；中文目录名照常百分号编码
        let req = c
            .propfind_request("/QuestionVault/题库", "1")
            .build()
            .unwrap();
        let url = req.url().as_str().to_string();
        assert!(
            url.ends_with("/dav/QuestionVault/%E9%A2%98%E5%BA%93/"),
            "集合 PROPFIND 必须带尾斜杠：{url}"
        );
        // 已有斜杠 → 原样保留，不 double
        let req = c
            .propfind_request("/QuestionVault/x/", "1")
            .build()
            .unwrap();
        assert!(req.url().as_str().ends_with("/dav/QuestionVault/x/"));
    }

    #[test]
    fn listing_diag_records_status_raw_and_samples() {
        let mut d = ListingDiag::default();
        let e = |h: &str| DavEntry {
            href: h.into(),
            size: 1,
            mtime_str: String::new(),
            is_dir: false,
        };
        d.record(207, &[e("/dav/Q/a.md"), e("/dav/Q/b.md")], false);
        d.record(207, &[e("/dav/Q/sub")], true);
        d.record(207, &[e("/dav/Q/sub/c.md")], false);
        assert_eq!(d.raw_entries, 4);
        assert_eq!(d.first_status, Some(207));
        assert!(d.used_infinity);
        assert_eq!(
            d.sample_hrefs,
            vec!["/dav/Q/a.md", "/dav/Q/b.md", "/dav/Q/sub"]
        );
        // 样例上限 3 个
        let mut d2 = ListingDiag::default();
        d2.record(207, &[e("1"), e("2"), e("3"), e("4")], false);
        assert_eq!(d2.sample_hrefs.len(), 3);
    }

    #[test]
    fn norm_remote_dir_strips_duplicate_dav_prefix() {
        // v0.44.4 回归：用户把 /dav 填进远程目录 → …/dav/dav/xxx → 坚果云 409 AncestorsNotFound
        let srv = "https://dav.jianguoyun.com/dav/";
        assert_eq!(
            norm_remote_dir_for("/dav/QuestionVault", srv),
            "/QuestionVault"
        );
        assert_eq!(norm_remote_dir_for("/dav", srv), "");
        assert_eq!(norm_remote_dir_for("/QuestionVault", srv), "/QuestionVault");
        assert_eq!(norm_remote_dir_for("", srv), "");
        assert_eq!(norm_remote_dir_for("/dav/dav/x", srv), "/x"); // 多重剥段（理论兜底）
                                                                  // 整段匹配：/davison 不能被 /dav 剥
        assert_eq!(norm_remote_dir_for("/davison/x", srv), "/davison/x");
        // 非坚果云服务器不受影响
        let other = "https://example.com/webdav";
        assert_eq!(norm_remote_dir_for("/webdav/q", other), "/q");
        assert_eq!(norm_remote_dir_for("/data/q", other), "/data/q");
    }

    #[test]
    fn resume_after_cancel_only_uploads_remaining() {
        // v0.44.15 取消后续传正确性（用户要求验证"停止后下次能否接着传完"）：
        // 模拟同步到一半被取消后的三方状态——
        // f1/f2：已在远端清单（清单批回写时记上）；
        // f3/f4：已 PUT 成功但清单还没来得及回写（只有本地指纹，即"信任"情形）；
        // f5/f6：还排没来得及传（本地有、清单无、无指纹）。
        // 期望：续传只上传 f5/f6；f1~f4 全部不重传。
        let local: Vec<FileMeta> = (1..=6).map(|i| fm(&format!("f{i}.md"), 10, i)).collect();
        let remote = vec![fm("f1.md", 10, 1), fm("f2.md", 10, 2)];
        let mut state = SyncState {
            remote_root: "/Q".into(),
            entries: BTreeMap::new(),
            last_full_check: 0,
        };
        // 清单口径指纹（remote 元数据 = 清单记录）
        for i in [1i64, 2] {
            state.entries.insert(
                format!("f{i}.md"),
                SyncEntry {
                    local_mtime: i,
                    local_size: 10,
                    remote_mtime: i,
                    remote_size: 10,
                },
            );
        }
        // 上传口径指纹（remote 元数据 = 本地，清单缺失）
        for i in [3i64, 4] {
            state.entries.insert(
                format!("f{i}.md"),
                SyncEntry {
                    local_mtime: i,
                    local_size: 10,
                    remote_mtime: i,
                    remote_size: 10,
                },
            );
        }
        let plan = build_plan(&local, &remote, &state);
        assert_eq!(
            plan.uploads,
            vec!["f5.md".to_string(), "f6.md".to_string()],
            "续传必须只传未传过的"
        );
        assert_eq!(plan.trusted, 2, "f3/f4 应凭指纹信任");
        // unchanged 含信任文件（信任分支同时累加两者）：f1/f2 不变 + f3/f4 信任 = 4
        assert_eq!(plan.unchanged, 4);
        assert!(plan.downloads.is_empty() && plan.conflicts.is_empty());
        // 全量校验口径（trust=false）：清单缺失的 f3/f4 必须回到待传列表
        let plan_fc = build_plan_with(&local, &remote, &state, false);
        assert_eq!(plan_fc.uploads.len(), 4, "全量校验时 f3/f4 也要重传");
        assert_eq!(plan_fc.trusted, 0);
    }

    #[test]
    fn full_check_does_not_mass_download_on_clock_skew() {
        // v0.44.16 回归守卫（用户实测"点继续同步全部重下，之前的都没了"）：
        // 上传口径指纹 remote_mtime = 本地时钟；全量校验真实列举 = 服务器时钟。
        // 时钟差几秒不得把整库误判为"远端变了"→ 集体下载覆盖本地。
        let local = vec![
            fm("a.md", 10, 1000),
            fm("b.md", 10, 2000),
            fm("c.md", 10, 3000),
        ];
        // 服务器时钟比 Mac 快 7 秒，文件大小一致
        let remote = vec![
            fm("a.md", 10, 1007),
            fm("b.md", 10, 2007),
            fm("c.md", 10, 3007),
        ];
        let mut state = SyncState {
            remote_root: "/Q".into(),
            entries: BTreeMap::new(),
            last_full_check: 0,
        };
        for (name, m) in [("a.md", 1000i64), ("b.md", 2000), ("c.md", 3000)] {
            // 上传口径：remote 元数据 == 本地
            state.entries.insert(
                name.to_string(),
                SyncEntry {
                    local_mtime: m,
                    local_size: 10,
                    remote_mtime: m,
                    remote_size: 10,
                },
            );
        }
        // 场景 1：时钟偏差 + 同大小 → 全库判未变，零下载零上传
        let plan = build_plan_with(&local, &remote, &state, false);
        assert_eq!(
            plan.downloads.len(),
            0,
            "时钟偏差不得触发下载：{:?}",
            plan.downloads
        );
        assert_eq!(plan.uploads.len(), 0);
        assert_eq!(plan.conflicts.len(), 0);
        assert_eq!(plan.unchanged, 3);
        // 场景 2：远端大小真的变了（12 ≠ 10）→ 必须判为远端改动 → 下载
        let remote_c_changed = vec![fm("c.md", 12, 3007)];
        let plan_c = build_plan_with(&[fm("c.md", 10, 3000)], &remote_c_changed, &state, false);
        assert_eq!(plan_c.downloads, vec!["c.md".to_string()]);
        // 场景 3：远端真实缺失 → 重新上传（自动校验的修复力保留）
        let remote_missing = vec![fm("a.md", 10, 1007)];
        let plan3 = build_plan_with(&local, &remote_missing, &state, false);
        assert_eq!(plan3.uploads, vec!["b.md".to_string(), "c.md".to_string()]);
    }

    #[test]
    fn rate_limit_pace_bumps_caps_and_decays() {
        // v0.44.12 自适应限速：429 翻倍升速（3s 起步、30s 封顶），成功 30 次减半
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: String::new(),
            sync_git_dir: None,
        };
        let c = DavClient::new_with_timeout(&cfg, 5).unwrap();
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 0);
        c.bump_pace();
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 3);
        c.bump_pace();
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 6);
        c.bump_pace();
        c.bump_pace();
        c.bump_pace();
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 30, "限速应封顶 30s");
        for _ in 0..30 {
            c.decay_pace();
        }
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 15, "30 次成功减半");
        for _ in 0..30 {
            c.decay_pace();
        }
        assert_eq!(c.pace_secs.load(Ordering::Relaxed), 7);
    }

    #[test]
    fn vault_remote_root_uses_subfolder() {
        // v0.44.5：每库一个远端子文件夹（远程目录/<vault 文件夹名>）
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/dav/QuestionVault".into(), // 用户误填 /dav 也要能剥
            sync_git_dir: None,
        };
        assert_eq!(
            vault_remote_root(&cfg, Path::new("/Users/xj/ProblemVault/Test")),
            "/QuestionVault/Test"
        );
        // 远程目录留空 → 直接用 /vault_key
        let cfg2 = WebDavConfig {
            remote_dir: "".into(),
            ..cfg.clone()
        };
        assert_eq!(
            vault_remote_root(&cfg2, Path::new("/a/My Vault")),
            "/My Vault"
        );
        // 根路径无文件夹名 → 兜底 vault
        assert_eq!(vault_remote_root(&cfg2, Path::new("/")), "/vault");
    }

    #[test]
    fn app_settings_remote_path_uses_root_folder() {
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/dav/QuestionVault".into(),
            sync_git_dir: None,
        };
        assert_eq!(
            app_settings_remote_path(&cfg),
            "/QuestionVault/_qv_app/settings.json"
        );
        let empty = WebDavConfig {
            remote_dir: String::new(),
            ..cfg
        };
        assert_eq!(app_settings_remote_path(&empty), "/_qv_app/settings.json");
    }

    #[test]
    fn missing_dir_chain_basic() {
        // v0.44.6：目录存在性记忆——已确认的目录零请求，只补真正缺失的层级（先父后子）
        let mut ensured: HashSet<String> = HashSet::new();
        ensured.insert("/Q/Test".into());
        // 全部缺失：从浅到深
        assert_eq!(
            missing_dir_chain("/Q/Test/questions/ch1", &ensured),
            vec![
                "/Q/Test/questions".to_string(),
                "/Q/Test/questions/ch1".to_string()
            ]
        );
        // 祖先已确认：只补叶子
        ensured.insert("/Q/Test/questions".into());
        assert_eq!(
            missing_dir_chain("/Q/Test/questions/ch1", &ensured),
            vec!["/Q/Test/questions/ch1".to_string()]
        );
        // 整链已确认：空
        ensured.insert("/Q/Test/questions/ch1".into());
        assert!(missing_dir_chain("/Q/Test/questions/ch1", &ensured).is_empty());
        // 单层且已确认：空；单层缺失：连其祖先一起补（此处 /Q 未确认）
        assert!(missing_dir_chain("/Q/Test", &ensured).is_empty());
        assert_eq!(
            missing_dir_chain("/Q/Other", &ensured),
            vec!["/Q".to_string(), "/Q/Other".to_string()]
        );
        // 补上 /Q 后再查：只单层
        ensured.insert("/Q".into());
        assert_eq!(
            missing_dir_chain("/Q/Other", &ensured),
            vec!["/Q/Other".to_string()]
        );
        // 根/空目录：空
        assert!(missing_dir_chain("", &ensured).is_empty());
        assert!(missing_dir_chain("/", &ensured).is_empty());
    }

    #[test]
    fn strip_root_variants() {
        assert_eq!(strip_root("/dav/Q/a/b.md", "/dav/Q"), Some("a/b.md".into()));
        assert_eq!(strip_root("/dav/Q/", "/dav/Q"), None);
        assert_eq!(
            strip_root("https://dav.example.com/dav/Q/a.md", "/dav/Q"),
            Some("a.md".into())
        );
        assert_eq!(strip_root("/other/x.md", "/dav/Q"), None);
        assert_eq!(strip_root("/a.md", ""), Some("a.md".into()));
    }

    #[test]
    fn canonical_href_root_includes_server_base_path() {
        // v0.45.3 根因回归守卫：base=https://host/dav 时 remote_root 被剥成
        // /QuestionVault/MA，而服务器 href 永远带 /dav——比较必须走 canonical()。
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/dav/QuestionVault".into(),
            sync_git_dir: None,
        };
        let c = DavClient::new(&cfg).unwrap();
        assert_eq!(c.canonical("/QuestionVault/MA"), "/dav/QuestionVault/MA");
        assert_eq!(
            strip_root(
                "/dav/QuestionVault/MA/questions/第四章/q1/question.md",
                &c.canonical("/QuestionVault/MA")
            )
            .as_deref(),
            Some("questions/第四章/q1/question.md")
        );
        // 不带 base_path 的旧比较方式全灭——正是这次事故的失败模式
        assert_eq!(
            strip_root(
                "/dav/QuestionVault/MA/questions/q1/question.md",
                "/QuestionVault/MA"
            ),
            None
        );
    }

    #[test]
    fn self_href_filter_matches_both_path_systems() {
        // 自身条目：两种路径体系（剥段后的 remote_dir 与带 /dav 的 canonical）都要认，
        // 否则剥不掉自身 → 自身被当子目录无限入栈（v0.45.3 修复时一并加固）。
        assert!(is_self_href(
            "/QuestionVault/MA",
            "/QuestionVault/MA",
            "/dav/QuestionVault/MA"
        ));
        assert!(is_self_href(
            "/dav/QuestionVault/MA/",
            "/QuestionVault/MA",
            "/dav/QuestionVault/MA"
        ));
        assert!(!is_self_href(
            "/dav/QuestionVault/MA/questions",
            "/QuestionVault/MA",
            "/dav/QuestionVault/MA"
        ));
        assert!(is_self_href("", "/x", "/dav/x"));
    }

    #[test]
    fn listing_rel_stack_avoids_doubling_base_path() {
        // 遍历栈存相对路径：子目录名从「带 /dav 的 href」对着「带 /dav 的 canonical 前缀」剥，
        // 剥下来的名字不含 /dav，拼回 remote_root 后喂给 url() 才不会出现 /dav/dav/...。
        let href = "/dav/QuestionVault/MA/questions/第四章";
        let dir_canonical = "/dav/QuestionVault/MA/questions";
        let name = strip_root(href, dir_canonical).unwrap();
        assert_eq!(name, "第四章");
        // 拼回 remote_root（不带 /dav）后 url() 正好得出服务器路径
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/dav/QuestionVault".into(),
            sync_git_dir: None,
        };
        let c = DavClient::new(&cfg).unwrap();
        let rel = format!("questions/{name}");
        assert_eq!(
            c.url(&format!("/QuestionVault/MA/{rel}")),
            "https://dav.jianguoyun.com/dav/QuestionVault/MA/questions/%E7%AC%AC%E5%9B%9B%E7%AB%A0"
        );
    }
}
