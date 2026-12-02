//! v0.44.0 WebDAV 双向同步（桌面与 iPad 两端内置同一套同步引擎）。
//!
//! 设计要点：
//! - 手动触发（应用内点「立即同步」），后台线程执行，进度走 sync-progress 事件；
//! - **不传播删除**（v1）：一端删除不影响另一端，靠人工清理，绝不丢数据；
//! - 无同步记录的文件（首次同步 / 换服务器）按 mtime 新者胜，避免存量题库被冲突复制淹没；
//! - 上次同步后**两端都改过** = 冲突：远端版本下载到 `.qb/conflicts/<时间戳>/`，
//!   本地版本上传为 `<路径>.qvconflict-<时间戳>`，双份都保留；
//! - `.qb/`（派生索引 + 锁 + 同步状态自身）与 `.git/`（可选）不参与同步；
//! - 同步状态（路径 → 双端 mtime/size 指纹）存 `.qb/sync_state.json`，同步结束后整体重建。
//!
//! 协议：PROPFIND（Depth: 1 逐目录遍历，先尝试 Depth: infinity 一次拿全）/ GET / PUT /
//! MKCOL / DELETE（v1 未用）。认证：HTTP Basic（坚果云等服务商使用「应用密码」）。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use crate::model::WebDavConfig;

// ---------------------------------------------------------------------------
// 元数据与同步状态
// ---------------------------------------------------------------------------

/// 远端清单的相对路径（相对 remote_root）。清单由同步引擎在每次同步后回写，
/// 记录「远端现在有哪些文件、各自的 mtime/size」。
const MANIFEST_REL: &str = ".qv-sync/manifest.json";
const MANIFEST_NAME: &str = "manifest.json";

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
}

/// 同步结果报告（sync-done 事件的载荷）。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub unchanged: usize,
    /// 冲突文件（双份都保留，本地副本在 .qb/conflicts/ 下）
    pub conflicts: Vec<String>,
    /// 个别文件失败（整体继续，不中断同步）
    pub errors: Vec<String>,
}

// ---------------------------------------------------------------------------
// 同步计划（纯函数，可单测）
// ---------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    pub uploads: Vec<String>,
    pub downloads: Vec<String>,
    pub conflicts: Vec<String>,
    pub unchanged: usize,
}

/// 计算同步计划。local/remote 均为 rel → meta 的列表（不要求有序）。
pub fn build_plan(local: &[FileMeta], remote: &[FileMeta], state: &SyncState) -> SyncPlan {
    let l: BTreeMap<&str, &FileMeta> = local.iter().map(|m| (m.rel.as_str(), m)).collect();
    let r: BTreeMap<&str, &FileMeta> = remote.iter().map(|m| (m.rel.as_str(), m)).collect();
    let mut plan = SyncPlan::default();

    let mut rels: Vec<&str> = l.keys().chain(r.keys()).copied().collect();
    rels.sort_unstable();
    rels.dedup();

    for rel in rels {
        match (l.get(rel), r.get(rel)) {
            (Some(_), None) => plan.uploads.push(rel.into()),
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
                    let remote_changed = b.mtime != e.remote_mtime || b.size != e.remote_size;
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
    let it = WalkDir::new(root).follow_links(false).sort_by_file_name().into_iter();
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
        let md = e.metadata().with_context(|| format!("读取元数据失败：{rel}"))?;
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out.push(FileMeta { rel, size: md.len(), mtime });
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

pub struct DavClient {
    http: reqwest::blocking::Client,
    base: String,
    auth: String,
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
fn vault_remote_root(cfg: &WebDavConfig, vault_root: &Path) -> String {
    let base = norm_remote_dir_for(&cfg.remote_dir, &cfg.server_url);
    let key = vault_key(vault_root);
    if base.is_empty() {
        format!("/{key}")
    } else {
        format!("{base}/{key}")
    }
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
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .context("创建 HTTP 客户端失败")?;
        Ok(Self { http, base, auth: format!("Basic {cred}") })
    }

    fn url(&self, remote_path: &str) -> String {
        // remote_path 形如 "/dav/QuestionVault/x.md"（已含 remote 根）
        format!("{}{}", self.base, encode_path(remote_path))
    }

    fn dav_method(s: &'static str) -> reqwest::Method {
        reqwest::Method::from_bytes(s.as_bytes()).expect("合法 HTTP 方法名")
    }

    /// PROPFIND Depth:1 列一个目录。返回除去目录自身外的条目。
    /// 目录不存在的多种服务器方言都视为空返回：
    /// 404 标准；410 坚果云 Gone；409 AncestorsNotFound（坚果云对祖先缺失的路径）。
    fn list_dir(&self, remote_dir: &str) -> Result<Vec<DavEntry>> {
        let resp = self
            .http
            .execute(
                self.propfind_request(remote_dir, "1")
                    .build()
                    .context("构造 PROPFIND 请求失败")?,
            )
            .with_context(|| format!("PROPFIND {remote_dir} 网络错误"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::GONE
            || status == reqwest::StatusCode::CONFLICT
        {
            return Ok(Vec::new());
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
        let mut entries = parse_multistatus(&text);
        // 去掉目录自身条目（href == 该目录路径，允许末尾斜杠差异）
        let self_href = remote_dir.trim_end_matches('/');
        entries.retain(|e| {
            let h = e.href.trim_end_matches('/');
            h != self_href && !h.is_empty()
        });
        Ok(entries)
    }

    /// 构造 PROPFIND 请求（list_dir / probe / list_all 的 infinity 尝试共用）。
    fn propfind_request(&self, remote_path: &str, depth: &str) -> reqwest::blocking::RequestBuilder {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;
        self.http
            .request(Self::dav_method("PROPFIND"), self.url(remote_path))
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
    pub fn list_all(
        &self,
        remote_root: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str, usize, usize),
    ) -> Result<Vec<FileMeta>> {
        // infinity 尝试
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;
        let infinity = self
            .http
            .execute(
                self.http
                    .request(Self::dav_method("PROPFIND"), self.url(remote_root))
                    .header("Depth", "infinity")
                    .header("Authorization", &self.auth)
                    .header("Content-Type", "application/xml")
                    .body(body)
                    .build()
                    .context("构造 PROPFIND 请求失败")?,
            )
            .ok()
            .filter(|r| r.status() == reqwest::StatusCode::MULTI_STATUS)
            .and_then(|r| r.text().ok())
            .map(|t| parse_multistatus(&t));
        if let Some(entries) = infinity {
            let files = entries_to_files(entries, remote_root);
            // 拿到了至少一个文件才采信（防止服务器返回空 207 误伤）；
            // 一个都没拿到则退化为逐目录遍历（空目录也会得到空结果，不会误传）
            if !files.is_empty() {
                return Ok(files);
            }
        }

        // 逐目录遍历
        let mut out = Vec::new();
        let mut dirs: Vec<String> = vec![remote_root.to_string()];
        let mut scanned = 0usize;
        while let Some(dir) = dirs.pop() {
            if cancel.load(Ordering::SeqCst) {
                bail!("已取消");
            }
            let entries = self.list_dir(&dir)?;
            scanned += 1;
            progress("扫描远端", scanned, scanned);
            for e in entries {
                if e.is_dir {
                    let sub = e.href.trim_end_matches('/').to_string();
                    if sub.matches('/').count() - remote_root.matches('/').count() > 64 {
                        continue; // 目录深度保护
                    }
                    dirs.push(sub);
                } else {
                    let rel = match strip_root(&e.href, remote_root) {
                        Some(r) => r,
                        None => continue,
                    };
                    let mtime = httpdate::parse_http_date(&e.mtime_str)
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    out.push(FileMeta { rel, size: e.size, mtime });
                }
            }
        }
        out.sort_by(|a, b| a.rel.cmp(&b.rel));
        Ok(out)
    }

    /// GET 下载并回写本地 mtime（下次比对才不至于被当成本地新改动回传）。
    pub fn download(&self, remote_path: &str, local_path: &Path, mtime_secs: i64) -> Result<()> {
        let resp = self
            .http
            .execute(
                self.http
                    .get(self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .build()
                    .context("构造 GET 请求失败")?,
            )
            .with_context(|| format!("下载失败：{remote_path}（网络错误）"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!("下载 {remote_path} 返回 {status}");
        }
        let bytes = resp.bytes().with_context(|| format!("读取下载内容失败：{remote_path}"))?;
        if let Some(parent) = local_path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("创建目录失败：{}", parent.display()))?;
        }
        fs::write(local_path, &bytes).with_context(|| format!("写入文件失败：{}", local_path.display()))?;
        let ft = filetime::FileTime::from_unix_time(mtime_secs, 0);
        let _ = filetime::set_file_mtime(local_path, ft); // 回写失败不阻断
        Ok(())
    }

    /// PUT 上传（自动补全远端父目录）。
    pub fn upload(&self, local_path: &Path, remote_path: &str) -> Result<()> {
        let bytes = fs::read(local_path).with_context(|| format!("读取文件失败：{}", local_path.display()))?;
        self.mkcol_all(remote_path.rsplit_once('/').map(|(d, _)| d).unwrap_or(""))?;
        let resp = self
            .http
            .execute(
                self.http
                    .request(Self::dav_method("PUT"), self.url(remote_path))
                    .header("Authorization", &self.auth)
                    .body(bytes)
                    .build()
                    .context("构造 PUT 请求失败")?,
            )
            .with_context(|| format!("上传失败：{remote_path}（网络错误）"))?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NO_CONTENT) {
            let t = resp.text().unwrap_or_default();
            bail!("上传 {remote_path} 返回 {status}：{}", t.chars().take(200).collect::<String>());
        }
        Ok(())
    }

    /// 逐级 MKCOL 确保远端目录存在（已存在返回 405，忽略）。
    fn mkcol_all(&self, remote_dir: &str) -> Result<()> {
        if remote_dir.is_empty() {
            return Ok(());
        }
        let parts: Vec<&str> = remote_dir.split('/').filter(|s| !s.is_empty()).collect();
        let mut cur = String::new();
        for p in parts {
            cur.push('/');
            cur.push_str(p);
            let resp = self
                .http
                .execute(
                    self.http
                        .request(Self::dav_method("MKCOL"), self.url(&cur))
                        .header("Authorization", &self.auth)
                        .build()
                        .context("构造 MKCOL 请求失败")?,
                )
                .with_context(|| format!("创建远端目录失败：{cur}（网络错误）"))?;
            let status = resp.status();
            // 405 = 目录已存在；409 AncestorsNotFound = 坚果云对创建失败/祖先缺失的方言，
            // 这里容忍（后续 PUT/PROPFIND 会暴露真实问题），其余状态才报错
            if !(status.is_success()
                || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
                || status == reqwest::StatusCode::CONFLICT)
            {
                let t = resp.text().unwrap_or_default();
                bail!("创建远端目录 {cur} 返回 {status}{}：{}", status_hint(status), t.chars().take(200).collect::<String>());
            }
        }
        Ok(())
    }

    /// 读取远端清单。404/410 → None（清单不存在）；内容损坏也按 None 处理
    /// （调用方会退化为全量列举并回写新清单，自愈）。
    pub fn get_manifest(&self, remote_root: &str) -> Result<Option<RemoteManifest>> {
        let path = format!("{remote_root}/{MANIFEST_REL}");
        let resp = self
            .http
            .execute(
                self.http
                    .get(self.url(&path))
                    .header("Authorization", &self.auth)
                    .build()
                    .context("构造 GET 请求失败")?,
            )
            .with_context(|| format!("读取远端清单失败（{path}，网络错误）"))?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
            return Ok(None);
        }
        if !status.is_success() {
            bail!("读取远端清单失败（{path}）返回 {status}{}", status_hint(status));
        }
        let text = resp.text().context("读取远端清单内容失败")?;
        Ok(serde_json::from_str(&text).ok())
    }

    /// 回写远端清单（上传 `.qv-sync/manifest.json`）。
    pub fn put_manifest(&self, remote_root: &str, files: &[FileMeta]) -> Result<()> {
        let dir = format!("{remote_root}/.qv-sync");
        self.mkcol_all(&dir)?;
        let manifest = RemoteManifest {
            version: 1,
            written_at: chrono::Utc::now().timestamp(),
            files: files.iter().cloned().map(|m| (m.rel.clone(), m)).collect(),
        };
        let json = serde_json::to_string(&manifest).context("序列化远端清单失败")?;
        let path = format!("{dir}/{MANIFEST_NAME}");
        let resp = self
            .http
            .execute(
                self.http
                    .request(Self::dav_method("PUT"), self.url(&path))
                    .header("Authorization", &self.auth)
                    .body(json)
                    .build()
                    .context("构造 PUT 请求失败")?,
            )
            .with_context(|| format!("回写远端清单失败（{path}，网络错误）"))?;
        let status = resp.status();
        if !(status.is_success() || status == reqwest::StatusCode::NO_CONTENT) {
            bail!("回写远端清单返回 {status}{}", status_hint(status));
        }
        Ok(())
    }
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
        let Some(rel) = strip_root(&e.href, remote_root) else { continue };
        let mtime = httpdate::parse_http_date(&e.mtime_str)
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out.push(FileMeta { rel, size: e.size, mtime });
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
                    cur = Some(DavEntry { href: String::new(), size: 0, mtime_str: String::new(), is_dir: false });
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
    let client = match DavClient::new(cfg) {
        Ok(c) => c,
        Err(e) => return DavTestResult { ok: false, message: format!("配置无效：{e:#}") },
    };
    // 第一步：服务器地址本身（PROPFIND Depth:0 于 server_url）
    let root_status = match client.probe("", "0") {
        Ok(s) => s,
        Err(e) => return DavTestResult { ok: false, message: format!("无法连接服务器：{e:#}") },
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
            Ok(s @ (reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE | reqwest::StatusCode::CONFLICT)) => {
                return DavTestResult {
                    ok: true,
                    message: format!("连接成功；远程目录 {remote_root} 尚不存在（{s}），同步时将自动创建"),
                };
            }
            Ok(s) => {
                return DavTestResult {
                    ok: false,
                    message: format!("远程目录探测失败：PROPFIND {remote_root} 返回 {s}{}", status_hint(s)),
                };
            }
            Err(e) => return DavTestResult { ok: false, message: format!("远程目录探测出错：{e:#}") },
        }
    }
    DavTestResult { ok: true, message: "连接成功".into() }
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
}

impl SyncStatusResult {
    fn msg(state: SyncStatus, message: impl Into<String>) -> Self {
        SyncStatusResult { state, uploads: 0, downloads: 0, message: message.into() }
    }
}

/// 轻量检查本库与远端的同步情况（打开题库时调用）：1 次 GET 清单 + 本地遍历 +
/// build_plan 三方比对。清单缺失时不做全量列举（避免每次打开都扫远端），
/// 按「有待同步」处理（首次使用/清单被清的场景正好需要同步）。
pub fn sync_status(vault_root: &Path, cfg: &WebDavConfig) -> SyncStatusResult {
    if cfg.server_url.trim().is_empty() || cfg.username.trim().is_empty() || cfg.password.trim().is_empty() {
        return SyncStatusResult::msg(SyncStatus::Unconfigured, "尚未配置 WebDAV（设置 → 同步）");
    }
    let client = match DavClient::new(cfg) {
        Ok(c) => c,
        Err(e) => return SyncStatusResult::msg(SyncStatus::Error, format!("配置无效：{e:#}")),
    };
    let remote_root = vault_remote_root(cfg, vault_root);
    let sync_git = cfg.sync_git_dir.unwrap_or(false);
    let local = match walk_local(vault_root, sync_git) {
        Ok(l) => l,
        Err(e) => return SyncStatusResult::msg(SyncStatus::Error, format!("读取本地题库失败：{e:#}")),
    };
    let mut remote_files: Vec<FileMeta> = match client.get_manifest(&remote_root) {
        Ok(Some(m)) => m.files.into_values().collect(),
        // 清单缺失 = 远端从未同步过或清单被清：不扫远端，按待同步处理
        Ok(None) => Vec::new(),
        Err(e) => return SyncStatusResult::msg(SyncStatus::Error, format!("读取远端清单失败：{e:#}")),
    };
    remote_files.retain(|f| {
        f.rel != ".qb"
            && !f.rel.starts_with(".qb/")
            && (sync_git || (f.rel != ".git" && !f.rel.starts_with(".git/")))
            && !f.rel.starts_with(".qv-sync/")
    });
    let state = load_state(vault_root);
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
        }
    } else {
        SyncStatusResult {
            state: SyncStatus::Pending,
            uploads: plan.uploads.len(),
            downloads: plan.downloads.len(),
            message: format!("待上传 {} 个、待下载 {} 个文件", plan.uploads.len(), plan.downloads.len()),
        }
    }
}

/// 执行一次完整同步（后台线程里跑；cancel 置位时在文件粒度中断）。
/// progress(phase, done, total, path)。
/// full_check = true 时忽略远端清单、做一次全量 PROPFIND 校验（慢、请求量大，按需使用）。
pub fn run_sync(
    vault_root: &Path,
    cfg: &WebDavConfig,
    full_check: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, usize, usize, &str),
) -> Result<SyncReport> {
    let client = DavClient::new(cfg)?;
    // v0.44.5 每库一个远端子文件夹：远程目录/<vault 文件夹名>
    let remote_root = vault_remote_root(cfg, vault_root);
    let sync_git = cfg.sync_git_dir.unwrap_or(false);

    // 0. 确保远端根目录存在（幂等；坚果云对已存在目录返回 405/409，忽略）
    client.mkcol_all(&remote_root)?;

    // 1. 远端视图：默认读清单（1 次 GET）；清单缺失/损坏或要求全量校验时退化为
    //    全量 PROPFIND 遍历并把结果回写为清单（一次性成本）。
    let scan_remote = |cancel: &AtomicBool, progress: &mut dyn FnMut(&str, usize, usize, &str)| -> Result<Vec<FileMeta>> {
        let files = client.list_all(&remote_root, cancel, &mut |ph, done, total| progress(ph, done, total, ""))?;
        client.put_manifest(&remote_root, &files)?;
        Ok(files)
    };
    let mut remote_files: Vec<FileMeta> = if full_check {
        progress("扫描远端", 0, 0, "（全量校验，请求量大，请耐心）");
        scan_remote(cancel, progress)?
    } else {
        match client.get_manifest(&remote_root)? {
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

    // 3. 计划
    let mut state = load_state(vault_root);
    if state.remote_root != remote_root {
        state.entries.clear();
        state.remote_root = remote_root.clone();
    }
    let plan = build_plan(&local_files, &remote_files, &state);
    let total = plan.uploads.len() + plan.downloads.len() + plan.conflicts.len();
    let mut report = SyncReport { unchanged: plan.unchanged, ..Default::default() };
    progress("同步", 0, total, "");

    // 4. 执行（单文件失败不中断）
    let mut done = 0usize;
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    // rel → 远端绝对路径（remote_root 已规范化为 "/xxx" 或空）
    let remote_of = |rel: &str| format!("{}/{}", remote_root, rel);

    for rel in &plan.uploads {
        if cancel.load(Ordering::SeqCst) {
            bail!("已取消");
        }
        let local = vault_root.join(rel);
        match client.upload(&local, &remote_of(rel)) {
            Ok(()) => {
                report.uploaded += 1;
                progress("上传", done + 1, total, rel);
            }
            Err(e) => report.errors.push(format!("{rel}：{e:#}")),
        }
        done += 1;
    }

    for rel in &plan.downloads {
        if cancel.load(Ordering::SeqCst) {
            bail!("已取消");
        }
        let entry = remote_files.iter().find(|m| m.rel == *rel);
        let mtime = entry.map(|m| m.mtime).unwrap_or(0);
        let local = vault_root.join(rel);
        match client.download(&remote_of(rel), &local, mtime) {
            Ok(()) => {
                report.downloaded += 1;
                progress("下载", done + 1, total, rel);
            }
            Err(e) => report.errors.push(format!("{rel}：{e:#}")),
        }
        done += 1;
    }

    for rel in &plan.conflicts {
        if cancel.load(Ordering::SeqCst) {
            bail!("已取消");
        }
        // 双份保留：本地版本上传为 <rel>.qvconflict-<ts>；远端版本下载到 .qb/conflicts/<ts>/<rel>
        let local = vault_root.join(rel);
        let remote = remote_of(rel);
        let mut ok = true;
        if let Err(e) = client.upload(&local, &format!("{remote}.qvconflict-{ts}")) {
            report.errors.push(format!("{rel} 冲突备份上传失败：{e:#}"));
            ok = false;
        }
        let mtime = remote_files.iter().find(|m| m.rel == *rel).map(|m| m.mtime).unwrap_or(0);
        let copy_rel = format!("conflicts/{ts}/{rel}");
        match client.download(&remote, &vault_root.join(".qb").join(&copy_rel), mtime) {
            Ok(()) => {}
            Err(e) => {
                report.errors.push(format!("{rel} 冲突副本下载失败：{e:#}"));
                ok = false;
            }
        }
        if ok {
            report.conflicts.push(rel.clone());
        }
        done += 1;
        progress("冲突处理", done, total, rel);
    }

    // 5. 重建远端视图 + 同步状态：上传成功的文件以本地元数据为准写入清单
    // （远端真实 mtime 以服务器时钟为准，但清单是本引擎的权威视图，自洽即可）；
    // 下载/未变化的文件沿用第 1 步得到的远端元数据。失败/取消的条目没有指纹，
    // 下次同步会重试——这正是自愈想要的。不再全量重列远端（坚果云限流友好）。
    if !cancel.load(Ordering::SeqCst) {
        let fresh_local = walk_local(vault_root, sync_git)?;
        let mut view: BTreeMap<String, FileMeta> =
            remote_files.iter().cloned().map(|m| (m.rel.clone(), m)).collect();
        for rel in &plan.uploads {
            if let Some(l) = fresh_local.iter().find(|m| m.rel == *rel) {
                view.insert(rel.clone(), l.clone());
            }
        }
        let new_files: Vec<FileMeta> = view.values().cloned().collect();
        if let Err(e) = client.put_manifest(&remote_root, &new_files) {
            report.errors.push(format!("远端清单回写失败（不影响本次同步，下次将全量校验）：{e:#}"));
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
        if let Err(e) = save_state(vault_root, &state) {
            report.errors.push(format!("同步状态保存失败（不影响数据）：{e:#}"));
        }
    }

    Ok(report)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fm(rel: &str, size: u64, mtime: i64) -> FileMeta {
        FileMeta { rel: rel.into(), size, mtime }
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
        assert_eq!(decode_path(&encode_path("/QuestionVault/第一章/a b.md")), "/QuestionVault/第一章/a b.md");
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
        let mut state = SyncState { remote_root: "/Q".into(), entries: BTreeMap::new() };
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
        state.entries.insert("a.md".into(), SyncEntry { local_mtime: 100, local_size: 10, remote_mtime: 90, remote_size: 10 });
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
            FileMeta { rel: "questions/第一章/q_1/body.md".into(), size: 42, mtime: 1733100000 },
        );
        let m = RemoteManifest { version: 1, written_at: 1733100001, files };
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
        assert_eq!(c.url("/QuestionVault"), "https://dav.jianguoyun.com/dav/QuestionVault");
        assert_eq!(c.url("/QuestionVault/第一章/a.md"), "https://dav.jianguoyun.com/dav/QuestionVault/%E7%AC%AC%E4%B8%80%E7%AB%A0/a.md");
    }

    #[test]
    fn norm_remote_dir_strips_duplicate_dav_prefix() {
        // v0.44.4 回归：用户把 /dav 填进远程目录 → …/dav/dav/xxx → 坚果云 409 AncestorsNotFound
        let srv = "https://dav.jianguoyun.com/dav/";
        assert_eq!(norm_remote_dir_for("/dav/QuestionVault", srv), "/QuestionVault");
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
    fn vault_remote_root_uses_subfolder() {
        // v0.44.5：每库一个远端子文件夹（远程目录/<vault 文件夹名>）
        let cfg = WebDavConfig {
            server_url: "https://dav.jianguoyun.com/dav/".into(),
            username: "u".into(),
            password: "p".into(),
            remote_dir: "/dav/QuestionVault".into(), // 用户误填 /dav 也要能剥
            sync_git_dir: None,
        };
        assert_eq!(vault_remote_root(&cfg, Path::new("/Users/xj/ProblemVault/Test")), "/QuestionVault/Test");
        // 远程目录留空 → 直接用 /vault_key
        let cfg2 = WebDavConfig { remote_dir: "".into(), ..cfg.clone() };
        assert_eq!(vault_remote_root(&cfg2, Path::new("/a/My Vault")), "/My Vault");
        // 根路径无文件夹名 → 兜底 vault
        assert_eq!(vault_remote_root(&cfg2, Path::new("/")), "/vault");
    }

    #[test]
    fn strip_root_variants() {
        assert_eq!(strip_root("/dav/Q/a/b.md", "/dav/Q"), Some("a/b.md".into()));
        assert_eq!(strip_root("/dav/Q/", "/dav/Q"), None);
        assert_eq!(strip_root("https://dav.example.com/dav/Q/a.md", "/dav/Q"), Some("a.md".into()));
        assert_eq!(strip_root("/other/x.md", "/dav/Q"), None);
        assert_eq!(strip_root("/a.md", ""), Some("a.md".into()));
    }
}
