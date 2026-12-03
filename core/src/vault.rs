//! Vault 管理：目录布局、注册表（多课程切换）、进程锁、扫描建索引。

use crate::db::IndexDb;
use crate::frontmatter;
use crate::model::{BatchEditOp, VaultStats};
use crate::pipeline;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// 一个 vault 就是一个题库根目录，结构：
/// ```text
/// <root>/
/// ├── .qb/                  应用元数据（不同步、可重建）
/// │   ├── index.sqlite3     派生索引
/// │   ├── cache/tikz/       TikZ 渲染缓存（内容寻址）
/// │   ├── lock              进程锁
/// │   └── config.yaml       vault 级配置（预留：组卷默认参数、模板）
/// ├── questions/            题目（每题一个文件夹：question.md + 图片）
/// ├── exams/                组卷方案与导出的 .tex/.pdf
/// ├── inbox/                AI 导入待确认队列
/// └── templates/            用户自定义 LaTeX/Beamer 模板（覆盖内置）
/// ```
#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
}

impl Vault {
    pub fn create(root: &Path) -> Result<Self> {
        if root.exists() && fs::read_dir(root)?.next().is_some() {
            bail!("目录非空：请选择空目录创建新题库");
        }
        let v = Self {
            root: root.to_path_buf(),
        };
        for d in [
            "questions",
            "exams",
            "inbox",
            "templates",
            ".qb",
            ".qb/cache/tikz",
        ] {
            fs::create_dir_all(v.root.join(d))?;
        }
        Ok(v)
    }

    pub fn open(root: &Path) -> Result<Self> {
        let v = Self {
            root: root.to_path_buf(),
        };
        if !v.questions_dir().is_dir() {
            bail!("不是有效的题仓目录（缺少 questions/）：{:?}", root);
        }
        fs::create_dir_all(v.meta_dir())?;
        fs::create_dir_all(v.tikz_cache_dir())?;
        Ok(v)
    }

    pub fn questions_dir(&self) -> PathBuf {
        self.root.join("questions")
    }
    pub fn exams_dir(&self) -> PathBuf {
        self.root.join("exams")
    }
    pub fn inbox_dir(&self) -> PathBuf {
        self.root.join("inbox")
    }
    pub fn meta_dir(&self) -> PathBuf {
        self.root.join(".qb")
    }
    pub fn index_path(&self) -> PathBuf {
        self.meta_dir().join("index.sqlite3")
    }
    pub fn tikz_cache_dir(&self) -> PathBuf {
        self.meta_dir().join("cache").join("tikz")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.meta_dir().join("lock")
    }
    pub fn templates_dir(&self) -> PathBuf {
        self.root.join("templates")
    }

    /// v0.38.7 题库级配置（.qb/vault.json）：自定义来源大类等，跟随题库走、可重建。
    pub fn config_path(&self) -> PathBuf {
        self.meta_dir().join("vault.json")
    }

    pub fn load_config(&self) -> VaultConfig {
        fs::read_to_string(self.config_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save_config(&self, cfg: &VaultConfig) -> Result<()> {
        fs::write(self.config_path(), serde_json::to_string_pretty(cfg)?)?;
        Ok(())
    }

    /// 自定义来源大类列表（固定大类之外、用户在导入页自加的）。
    pub fn source_categories(&self) -> Vec<String> {
        self.load_config().source_categories
    }

    /// 新增一个自定义来源大类：去重（与固定大类、已有自定义都查重），上限 50 个。
    /// 返回 (更新后的完整列表, 是否新增成功)。
    pub fn add_source_category(&self, name: &str) -> Result<(Vec<String>, bool)> {
        let mut cfg = self.load_config();
        let s = name.trim();
        if s.is_empty() {
            bail!("大类名称不能为空");
        }
        if FIXED_SOURCES.contains(&s) || cfg.source_categories.iter().any(|x| x == s) {
            return Ok((cfg.source_categories, false));
        }
        cfg.source_categories.push(s.to_string());
        cfg.source_categories.truncate(50);
        self.save_config(&cfg)?;
        Ok((cfg.source_categories, true))
    }

    pub fn open_index(&self) -> Result<IndexDb> {
        IndexDb::open(&self.index_path())
    }

    /// 扫描 questions/ 全量重建索引；返回统计。
    pub fn scan(&self) -> Result<VaultStats> {
        self.scan_with(|_, _| {})
    }

    pub fn scan_with(&self, on_file: impl Fn(u32, &str)) -> Result<VaultStats> {
        let mut db = self.open_index()?;
        // v0.44.9 增量扫描：file_mtime+file_size 与索引一致的文件跳过解析与写入，
        // 重开题库只处理真正新增/改动/删除的题目；全部写入单事务提交。
        let meta_map = db.file_meta_map()?;
        let mut seen: Vec<String> = Vec::new();
        let mut pending: Vec<(String, crate::model::QuestionDoc, i64, i64)> = Vec::new();
        let mut n = 0u32;
        for entry in WalkDir::new(self.questions_dir())
            .max_depth(3)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let relpath = path
                .strip_prefix(self.questions_dir())
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let (mtime, size) = entry
                .metadata()
                .ok()
                .map(|md| {
                    let mt = md
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    (mt, md.len() as i64)
                })
                .unwrap_or((0, 0));
            if meta_map
                .get(&relpath)
                .map(|&(m, s)| m == mtime && s == size)
                .unwrap_or(false)
            {
                seen.push(relpath);
                continue; // 未改动：跳过解析与索引写入
            }
            let text = match fs::read_to_string(path) {
                Ok(t) => t,
                Err(_) => continue,
            };
            let Ok(doc) = frontmatter::parse_question(&text) else {
                continue;
            };
            if doc.meta.id.is_empty() {
                continue; // 无 id 的文件不索引（避免互相覆盖）
            }
            n += 1;
            on_file(n, &relpath);
            pending.push((relpath.clone(), doc, mtime, size));
            seen.push(relpath);
        }
        db.sync_scan(&pending, &seen)?;
        self.stats_with(&db)
    }

    pub fn stats(&self) -> Result<VaultStats> {
        let db = self.open_index()?;
        self.stats_with(&db)
    }

    fn stats_with(&self, db: &IndexDb) -> Result<VaultStats> {
        // 待入库题数 = 所有批次（inbox/<batch>/）下的 q_* 题目目录总数，
        // 而不是批次数——角标要反映「还有几题没确认」。
        let inbox_count = fs::read_dir(self.inbox_dir())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .map(|batch| {
                        fs::read_dir(batch.path())
                            .map(|qrd| {
                                qrd.filter_map(|e| e.ok())
                                    .filter(|e| e.path().is_dir())
                                    .count() as u32
                            })
                            .unwrap_or(0)
                    })
                    .sum()
            })
            .unwrap_or(0);
        Ok(VaultStats {
            question_count: db.count_questions()?,
            inbox_count,
            exam_count: db.list_exams()?.len() as u32,
            chapters: db.chapters()?,
            qtypes: db.qtypes()?,
            sources: db.sources()?,
        })
    }

    /// 题目 ID → questions/ 下的绝对路径（约定：文件夹名即题目 ID）。
    pub fn question_dir(&self, id: &str) -> PathBuf {
        self.questions_dir().join(id)
    }

    /// 批量修改一组题目的 frontmatter/正文（批量编辑对话框）。
    /// 逐题读文件、应用操作、回写并重建索引；返回实际改动的题数。
    /// 章节归属不在此处理（拖放/章节命令负责搬移文件夹）。
    pub fn batch_edit(&self, db: &IndexDb, ids: &[String], op: &BatchEditOp) -> Result<u32> {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let mut changed = 0u32;
        for id in ids {
            let Some(rec) = db.get_question(id)? else {
                continue;
            };
            let mut doc = rec.doc;
            let mut touched = false;
            if let Some(s) = &op.set_source {
                let s = s.trim();
                if !s.is_empty() && doc.meta.source.as_deref() != Some(s) {
                    doc.meta.source = Some(s.to_string());
                    touched = true;
                }
            } else if op.clear_source && doc.meta.source.is_some() {
                doc.meta.source = None;
                touched = true;
            }
            if let Some(s) = &op.set_source_detail {
                let s = s.trim();
                if doc.meta.source_detail.as_deref() != Some(s) {
                    doc.meta.source_detail = Some(s.to_string());
                    touched = true;
                }
            } else if op.clear_source_detail && doc.meta.source_detail.is_some() {
                doc.meta.source_detail = None;
                touched = true;
            }
            if let Some(d) = op.set_difficulty {
                if !(1..=5).contains(&d) {
                    bail!("难度必须在 1-5 之间");
                }
                if doc.meta.difficulty != Some(d) {
                    doc.meta.difficulty = Some(d);
                    touched = true;
                }
            } else if op.clear_difficulty && doc.meta.difficulty.is_some() {
                doc.meta.difficulty = None;
                touched = true;
            }
            if let Some(t) = &op.set_qtype {
                let t = t.trim();
                if !t.is_empty() && doc.meta.qtype.as_deref() != Some(t) {
                    doc.meta.qtype = Some(t.to_string());
                    touched = true;
                }
            } else if op.clear_qtype && doc.meta.qtype.is_some() {
                doc.meta.qtype = None;
                touched = true;
            }
            if op.strip_score {
                if doc.meta.score.is_some() {
                    doc.meta.score = None;
                    touched = true;
                }
                let stripped = pipeline::strip_leading_score(&doc.body);
                if stripped.len() != doc.body.len() {
                    doc.body = stripped.to_string();
                    touched = true;
                }
            }
            if !touched {
                continue;
            }
            doc.meta.updated = Some(today.clone());
            let path = self.questions_dir().join(&rec.relpath);
            fs::write(&path, frontmatter::render_question(&doc))?;
            let (mt, sz) = fs::metadata(&path)
                .map(|md| {
                    let mt = md
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    (mt, md.len() as i64)
                })
                .unwrap_or((0, 0));
            db.upsert_question_meta(&rec.relpath, &doc, mt, sz)?;
            changed += 1;
        }
        Ok(changed)
    }
}

// ---------- 进程锁 ----------

/// 防止两个应用实例同时打开同一 vault。
/// 锁文件记录 pid。acquire 时检查 pid 是否存活：
/// 存活且锁龄 < 24h → 拒绝（正常双开保护）；pid 已死（崩溃/强退残留）→ 立即自动接管。
pub struct VaultLock {
    path: PathBuf,
}

/// 判断 pid 对应的进程是否还活着。
#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // kill(pid, 0)：进程存在且可被信号 → 0；ESRCH → 已死；EPERM → 存在但无权（视为活着）
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}")])
        .stdout(std::process::Stdio::piped())
        .output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout);
            !(s.contains("No tasks") || s.contains("没有运行的任务"))
        }
        Err(_) => true, // 无法判断时保守视为存活
    }
}

impl VaultLock {
    pub fn acquire(vault: &Vault) -> Result<Self> {
        if let Ok(content) = fs::read_to_string(vault.lock_path()) {
            let pid: u32 = content
                .trim()
                .chars()
                .take(10)
                .collect::<String>()
                .parse()
                .unwrap_or(0);
            let age_secs = fs::metadata(vault.lock_path())
                .and_then(|m| m.modified())
                .and_then(|t| {
                    t.elapsed()
                        .map_err(|_| std::io::Error::from(std::io::ErrorKind::Other))
                })
                .map(|e| e.as_secs())
                .unwrap_or(0);
            if pid != 0 && pid_alive(pid) && age_secs < 24 * 3600 {
                bail!("该题库已被另一个进程打开（pid {pid}）。请先关闭那个窗口。");
            }
            // pid 已死 / 无法解析 / 锁龄超 24h：视为残留，接管
            let _ = fs::remove_file(vault.lock_path());
        }
        fs::write(vault.lock_path(), format!("{}", std::process::id()))?;
        Ok(Self {
            path: vault.lock_path(),
        })
    }
}

impl Drop for VaultLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

// ---------- 注册表（多 vault 切换） ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisteredVault {
    pub name: String,
    pub path: String,
    pub last_opened: Option<String>,
}

/// 平台配置目录根。iOS 上 dirs 无任何平台实现（返回 None），
/// Tauri iOS 沙盒里 HOME 即应用容器根（/var/mobile/Containers/Data/Application/<UUID>），
/// 其下 Library/Application Support 可写且在容器内稳定。
#[cfg(not(target_os = "ios"))]
fn base_config_dir() -> Option<PathBuf> {
    dirs::config_dir()
}

#[cfg(target_os = "ios")]
fn base_config_dir() -> Option<PathBuf> {
    std::env::home_dir()
        .map(|h| h.join("Library").join("Application Support"))
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Library").join("Application Support"))
        })
}

fn app_config_dir() -> Result<PathBuf> {
    let dir = base_config_dir()
        .context("无法确定系统配置目录")?
        .join("QuestionVault");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn registry_path() -> Result<PathBuf> {
    Ok(app_config_dir()?.join("vaults.json"))
}

/// iOS 默认题库路径：应用容器 Documents/QuestionVault（Files App 可见），
/// v0.45.0 iPad 版第 1 期起 iOS 固定单题库入口（无目录浏览 UI）。
#[cfg(target_os = "ios")]
pub fn default_vault_path() -> Result<PathBuf> {
    let home = std::env::home_dir()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .context("无法确定应用容器目录")?;
    Ok(home.join("Documents").join("QuestionVault"))
}

pub fn list_vaults() -> Result<Vec<RegisteredVault>> {
    let path = registry_path()?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

pub fn register_vault(name: &str, path: &Path) -> Result<()> {
    let mut vaults = list_vaults()?;
    let p = path.to_string_lossy().to_string();
    if !vaults.iter().any(|v| v.path == p) {
        vaults.push(RegisteredVault {
            name: name.into(),
            path: p,
            last_opened: None,
        });
        save_registry(&vaults)?;
    }
    Ok(())
}

pub fn unregister_vault(path: &str) -> Result<()> {
    let mut vaults = list_vaults()?;
    vaults.retain(|v| v.path != path);
    save_registry(&vaults)
}

pub fn touch_vault(path: &str) -> Result<()> {
    let mut vaults = list_vaults()?;
    let now = crate::model::today();
    for v in vaults.iter_mut() {
        if v.path == path {
            v.last_opened = Some(now.clone());
        }
    }
    save_registry(&vaults)
}

fn save_registry(vaults: &[RegisteredVault]) -> Result<()> {
    fs::write(registry_path()?, serde_json::to_string_pretty(vaults)?)?;
    Ok(())
}

/// 应用级设置（与 vault 无关：LLM / OCR 配置等）。存于系统配置目录。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppSettings {
    pub llm: Option<crate::model::LlmConfig>,
    pub ocr: Option<crate::model::OcrConfig>,
    /// v0.32.0 智能助手的独立模型配置（字段留空时沿用 llm 配置）
    #[serde(default)]
    pub assistant: Option<crate::model::AssistantConfig>,
    /// 「其它」来源里用户自填过的来源（新→旧），导入时自动记住，供下次直接选择
    #[serde(default)]
    pub custom_sources: Vec<String>,
    /// v0.44.0 WebDAV 同步（None = 未配置；serde(default) 兼容旧 settings.json）
    #[serde(default)]
    pub webdav: Option<crate::model::WebDavConfig>,
}

/// v0.38.7 题库级配置（存 .qb/vault.json，不同步、可随手删——只是便利项）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultConfig {
    /// 用户在导入页自加的自定义来源大类（固定大类之外）
    #[serde(default)]
    pub source_categories: Vec<String>,
}

/// 内置来源选项：这些不记入 custom_sources。
pub const FIXED_SOURCES: [&str; 8] = [
    "教科书",
    "习题集",
    "网络资源",
    "试卷",
    "竞赛",
    "考研真题",
    "自拟题目",
    "其它",
];

impl AppSettings {
    /// 记住一个自定义来源：去重、置前、上限 50 条。返回是否有改动。
    pub fn remember_custom_source(&mut self, source: &str) -> bool {
        let s = source.trim();
        if s.is_empty() || FIXED_SOURCES.contains(&s) {
            return false;
        }
        if self.custom_sources.first().map(String::as_str) == Some(s) {
            return false;
        }
        self.custom_sources.retain(|x| x != s);
        self.custom_sources.insert(0, s.to_string());
        self.custom_sources.truncate(50);
        true
    }
}

pub fn settings_path() -> Result<PathBuf> {
    Ok(app_config_dir()?.join("settings.json"))
}

pub fn load_settings() -> AppSettings {
    settings_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &AppSettings) -> Result<()> {
    fs::write(settings_path()?, serde_json::to_string_pretty(s)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SearchFilter;

    #[test]
    fn remember_custom_source_dedup_and_cap() {
        let mut s = AppSettings::default();
        // 自定义来源记入，新→旧
        assert!(s.remember_custom_source("2024 秋季期中试卷"));
        assert_eq!(s.custom_sources, vec!["2024 秋季期中试卷"]);
        // 重复记住：去重置前，不新增
        assert!(s.remember_custom_source("2023 期末试卷"));
        assert_eq!(s.custom_sources, vec!["2023 期末试卷", "2024 秋季期中试卷"]);
        assert!(!s.remember_custom_source("2023 期末试卷"));
        assert_eq!(s.custom_sources.len(), 2);
        // 内置选项与空串不记
        assert!(!s.remember_custom_source("教科书"));
        assert!(!s.remember_custom_source("其它"));
        assert!(!s.remember_custom_source("   "));
        // 上限 50 条
        for i in 0..60 {
            s.remember_custom_source(&format!("来源{i}"));
        }
        assert_eq!(s.custom_sources.len(), 50);
        assert_eq!(s.custom_sources[0], "来源59");
    }

    /// v0.38.7：自定义来源大类存 .qb/vault.json，去重（固定大类/已有自定义），随题库走。
    #[test]
    fn source_categories_dedup_and_persist() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let v = Vault::create(&root).unwrap();
        assert!(v.source_categories().is_empty());
        // 新增成功并落盘（注意「考研真题」v0.38.7 起是固定大类，不能用作自定义名）
        let (list, added) = v.add_source_category("  期末真题  ").unwrap();
        assert!(added);
        assert_eq!(list, vec!["期末真题"]);
        let v2 = Vault::open(&root).unwrap();
        assert_eq!(v2.source_categories(), vec!["期末真题"]);
        // 与固定大类重复 → 不新增
        let (list, added) = v.add_source_category("教科书").unwrap();
        assert!(!added);
        assert_eq!(list.len(), 1);
        let (list, added) = v.add_source_category("考研真题").unwrap();
        assert!(!added);
        assert_eq!(list.len(), 1);
        // 与已有自定义重复 → 不新增
        let (list, added) = v.add_source_category("期末真题").unwrap();
        assert!(!added);
        assert_eq!(list.len(), 1);
        // 空串报错
        assert!(v.add_source_category("   ").is_err());
    }

    /// 回归测试：导入进「待入库」（inbox）的题目绝不能进入检索/组卷候选池。
    /// 历史上用户报告"导入教科书题目后突然出现在智能组卷界面"——本测试锁定
    /// 唯一合法路径：必须先「确认入库」（accept）移动进 questions/ 才被索引。
    #[test]
    fn inbox_questions_never_enter_exam_pool_until_accepted() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let v = Vault::create(&root).unwrap();
        // 模拟导入管线 write_draft 的产物：inbox/<batch>/q_<id>/question.md
        let qdir = v.inbox_dir().join("batch-20261026-abcd").join("q_import1");
        fs::create_dir_all(&qdir).unwrap();
        fs::write(
            qdir.join("question.md"),
            "---\nid: q_import1\ntype: 计算题\nchapter: 极限\ndifficulty: 3\nsource: 教科书\n---\n\n求极限。",
        )
        .unwrap();
        let pool_filter = || SearchFilter {
            chapters: Vec::new(),
            qtype: None,
            difficulty_min: None,
            difficulty_max: None,
            knowledge: Vec::new(),
            source_sel: Vec::new(),
            has_images: None,
            has_answer: None,
            sort: None,
            sort_asc: None,
            limit: Some(100_000),
        };
        // 待入库状态：扫描后也不在候选池
        v.scan().unwrap();
        let db = v.open_index().unwrap();
        assert_eq!(
            db.search("", &pool_filter()).unwrap().len(),
            0,
            "待入库题目不得进入组卷候选池"
        );
        assert!(db.get_question("q_import1").unwrap().is_none());
        // 确认入库后：移动进 questions/<章节>/ 并进入候选池
        let dst =
            crate::pipeline::accept_inbox_item(&v, "batch-20261026-abcd", "import1", None).unwrap();
        assert!(dst.starts_with(v.questions_dir()));
        v.scan().unwrap();
        assert_eq!(
            db.search("", &pool_filter()).unwrap().len(),
            1,
            "确认入库后应进入组卷候选池"
        );
        assert!(db.get_question("q_import1").unwrap().is_some());
        // 丢弃路径：discard 后仍在池外
        let qdir2 = v.inbox_dir().join("batch-20261026-abcd").join("q_import2");
        fs::create_dir_all(&qdir2).unwrap();
        fs::write(
            qdir2.join("question.md"),
            "---\nid: q_import2\n---\n\n另一题。",
        )
        .unwrap();
        crate::pipeline::discard_inbox_item(&v, "batch-20261026-abcd", "q_import2").unwrap();
        v.scan().unwrap();
        assert_eq!(db.search("", &pool_filter()).unwrap().len(), 1);
    }

    #[test]
    fn scan_is_incremental() {
        // v0.44.9：file_mtime+size 未变的题第二次扫描跳过；改动后必须拾取
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let v = Vault::create(&root).unwrap();
        let qdir = v.questions_dir().join("微积分").join("q0001");
        fs::create_dir_all(&qdir).unwrap();
        let qpath = qdir.join("question.md");
        fs::write(
            &qpath,
            "---\nid: q0001\ntype: 计算题\nchapter: 微积分\ndifficulty: 2\n---\n\n原题干内容。",
        )
        .unwrap();
        let stats = v.scan().unwrap();
        assert_eq!(stats.question_count, 1);

        // 无改动再扫：题数稳定、索引完好（跳过路径没把库搞坏）
        let stats = v.scan().unwrap();
        assert_eq!(stats.question_count, 1);
        let db = v.open_index().unwrap();
        assert!(db.get_question("q0001").unwrap().is_some());

        // 改内容并显式拨 mtime +2s（防同秒粒度），增量扫描必须拾取新内容
        fs::write(
            &qpath,
            "---\nid: q0001\ntype: 计算题\nchapter: 微积分\ndifficulty: 2\n---\n\n改后的题干内容。",
        )
        .unwrap();
        let cur = fs::metadata(&qpath).unwrap().modified().unwrap();
        let bumped = cur + std::time::Duration::from_secs(2);
        fs::set_times(&qpath, fs::FileTimes::new().set_modified(bumped)).unwrap();
        let stats = v.scan().unwrap();
        assert_eq!(stats.question_count, 1);
        let rec = db.get_question("q0001").unwrap().unwrap();
        assert!(
            rec.doc.body.contains("改后的题干内容"),
            "增量扫描未拾取改动"
        );
    }

    #[test]
    fn create_and_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let v = Vault::create(&root).unwrap();
        // 造一道题
        let qdir = v.questions_dir().join("极限").join("q0001");
        fs::create_dir_all(&qdir).unwrap();
        fs::write(
            qdir.join("question.md"),
            "---\nid: q0001\ntype: 计算题\nchapter: 极限\ndifficulty: 2\n---\n\n求 $\\lim x$。",
        )
        .unwrap();
        let stats = v.scan().unwrap();
        assert_eq!(stats.question_count, 1);
        assert_eq!(
            stats
                .chapters
                .iter()
                .map(|c| (c.chapter.as_str(), c.count))
                .collect::<Vec<_>>(),
            vec![("极限", 1)]
        );
        assert_eq!(stats.qtypes, vec!["计算题".to_string()]);
        // 删掉文件再扫描
        fs::remove_dir_all(&qdir).unwrap();
        let stats = v.scan().unwrap();
        assert_eq!(stats.question_count, 0);
    }

    #[test]
    fn batch_edit_meta_and_strip_score() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        let v = Vault::create(&root).unwrap();
        let mk = |id: &str, meta: &str, body: &str| {
            let qdir = v.questions_dir().join("极限").join(id);
            fs::create_dir_all(&qdir).unwrap();
            fs::write(
                qdir.join("question.md"),
                format!("---\nid: {id}\nchapter: 极限\n{meta}---\n\n{body}"),
            )
            .unwrap();
        };
        mk(
            "q1",
            "type: 计算题\ndifficulty: 2\nsource: 教科书\nscore: 5\n",
            "（本题 5 分）求极限。",
        );
        mk("q2", "difficulty: 4\n", "求导数。");
        v.scan().unwrap();
        let db = v.open_index().unwrap();
        // 设置来源 + 统一难度 + 去分值
        let op = BatchEditOp {
            set_source: Some("2023 期末试卷".into()),
            set_difficulty: Some(3),
            strip_score: true,
            ..Default::default()
        };
        let n = v.batch_edit(&db, &["q1".into(), "q2".into()], &op).unwrap();
        assert_eq!(n, 2);
        let d1 = db.get_question("q1").unwrap().unwrap().doc;
        assert_eq!(d1.meta.source.as_deref(), Some("2023 期末试卷"));
        assert_eq!(d1.meta.difficulty, Some(3));
        assert_eq!(d1.meta.score, None);
        assert_eq!(d1.body, "求极限。");
        assert!(d1.meta.updated.is_some());
        let d2 = db.get_question("q2").unwrap().unwrap().doc;
        assert_eq!(d2.meta.source.as_deref(), Some("2023 期末试卷"));
        // 清除来源 + 清除难度 + 设题型；未改动的题不计数
        let op2 = BatchEditOp {
            clear_source: true,
            clear_difficulty: true,
            set_qtype: Some("证明题".into()),
            ..Default::default()
        };
        let n2 = v
            .batch_edit(&db, &["q1".into(), "q2".into(), "不存在的id".into()], &op2)
            .unwrap();
        assert_eq!(n2, 2);
        let d1 = db.get_question("q1").unwrap().unwrap().doc;
        assert_eq!(d1.meta.source, None);
        assert_eq!(d1.meta.difficulty, None);
        assert_eq!(d1.meta.qtype.as_deref(), Some("证明题"));
        // 非法难度报错
        let op3 = BatchEditOp {
            set_difficulty: Some(9),
            ..Default::default()
        };
        assert!(v.batch_edit(&db, &["q1".into()], &op3).is_err());
    }

    #[test]
    fn lock_acquire_release() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(&tmp.path().join("v")).unwrap();
        let lock = VaultLock::acquire(&v).unwrap();
        assert!(v.lock_path().exists());
        // 二次获取应失败
        assert!(VaultLock::acquire(&v).is_err());
        drop(lock);
        assert!(!v.lock_path().exists());
        assert!(VaultLock::acquire(&v).is_ok());
    }

    #[test]
    fn lock_dead_pid_taken_over() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(&tmp.path().join("v")).unwrap();
        // 模拟崩溃残留：写一个已死的 pid（当前进程组之外的不存在进程）
        fs::write(v.lock_path(), "99999999").unwrap();
        let lock = VaultLock::acquire(&v).unwrap();
        assert_eq!(
            fs::read_to_string(v.lock_path()).unwrap(),
            format!("{}", std::process::id())
        );
        drop(lock);
        // 活着的 pid（本进程）持锁时仍应拒绝
        let _lock = VaultLock::acquire(&v).unwrap();
        assert!(VaultLock::acquire(&v).is_err());
    }
}
