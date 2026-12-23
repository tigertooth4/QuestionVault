//! Tauri 命令层：前端 ↔ 核心库的全部 IPC 入口。

use crate::state::{AppState, OpenVault};
use quizvault_core::chapters;
use quizvault_core::export::{self, ExamMode, WildcardReport};
#[cfg(not(target_os = "ios"))]
use quizvault_core::git as vgit;
use quizvault_core::model::*;
use quizvault_core::ocr::PageTranscriber;
use quizvault_core::pipeline::{self, ImportInput, ImportProgress};
use quizvault_core::vault::{self, AppSettings, RegisteredVault, Vault, VaultLock};
use quizvault_core::{
    answers as qanswers, compose, db::IndexDb, embed as qembed, frontmatter, sync as qsync, tikz,
};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

// ---------- vault 管理 ----------

#[derive(serde::Serialize, Clone)]
pub struct OpenResult {
    pub name: String,
    pub path: String,
    pub stats: VaultStats,
}

#[tauri::command]
pub fn list_vaults() -> Result<Vec<RegisteredVault>, String> {
    let mut vaults = vault::list_vaults().map_err(|e| format!("{e:#}"))?;
    for v in &mut vaults {
        v.last_updated = vault::vault_last_updated(Path::new(&v.path));
    }
    Ok(vaults)
}

#[tauri::command]
pub fn unregister_vault(path: String) -> Result<(), String> {
    vault::unregister_vault(&path).map_err(|e| format!("{e:#}"))
}

#[derive(serde::Serialize)]
pub struct DeleteVaultResult {
    pub trash_path: Option<String>,
}

#[tauri::command]
pub fn delete_vault(state: State<AppState>, path: String) -> Result<DeleteVaultResult, String> {
    let current = state.current.lock().map_err(|e| e.to_string())?;
    if current
        .as_ref()
        .is_some_and(|open| open.vault.root.to_string_lossy() == path.as_str())
    {
        return Err("当前题库正在使用，请先切换到其他题库后再删除".into());
    }
    drop(current);

    let root = PathBuf::from(&path);
    let registered = vault::list_vaults()
        .map_err(|e| format!("{e:#}"))?
        .iter()
        .any(|v| v.path == path);
    if !registered {
        return Err("题库未注册或已被移除".into());
    }
    if !root.exists() {
        vault::unregister_vault(&path).map_err(|e| format!("{e:#}"))?;
        return Ok(DeleteVaultResult { trash_path: None });
    }

    let v = Vault::open(&root).map_err(|e| format!("{e:#}"))?;
    let lock = VaultLock::acquire(&v).map_err(|e| format!("{e:#}"))?;
    drop(lock);

    let parent = root.parent().ok_or("无法确定题库的父目录")?;
    let trash_dir = parent.join(".QuestionVault-trash");
    fs::create_dir_all(&trash_dir).map_err(|e| format!("创建回收站失败：{e}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("读取系统时间失败：{e}"))?
        .as_nanos();
    let label = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "vault".into());
    let trash_path = trash_dir.join(format!("{label}-{stamp}"));
    fs::rename(&root, &trash_path)
        .map_err(|e| format!("移动题库到回收站失败：{e}（数据未删除）"))?;
    if let Err(e) = vault::unregister_vault(&path) {
        let _ = fs::rename(&trash_path, &root);
        return Err(format!("删除题库失败：{e:#}"));
    }
    Ok(DeleteVaultResult {
        trash_path: Some(trash_path.to_string_lossy().into_owned()),
    })
}

#[tauri::command]
pub fn current_vault(state: State<AppState>) -> Option<String> {
    let guard = state.current.lock().ok()?;
    guard
        .as_ref()
        .map(|o| o.vault.root.to_string_lossy().to_string())
}

#[tauri::command(async)]
pub fn create_vault(
    state: State<'_, AppState>,
    path: String,
    name: String,
) -> Result<OpenResult, String> {
    let root = PathBuf::from(&path);
    let v = Vault::create(&root).map_err(|e| format!("{e:#}"))?;
    vault::register_vault(&name, &root).map_err(|e| format!("{e:#}"))?;
    open_vault_inner(&state, &v, &path)
}

#[tauri::command(async)]
pub fn open_vault(state: State<'_, AppState>, path: String) -> Result<OpenResult, String> {
    let v = Vault::open(&PathBuf::from(&path)).map_err(|e| format!("{e:#}"))?;
    // 未注册则自动注册（以目录名命名）
    let registered = vault::list_vaults()
        .map_err(|e| format!("{e:#}"))?
        .iter()
        .any(|x| x.path == path);
    if !registered {
        let name = v
            .root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or(path.clone());
        vault::register_vault(&name, &v.root).map_err(|e| format!("{e:#}"))?;
    }
    vault::touch_vault(&path).map_err(|e| format!("{e:#}"))?;
    open_vault_inner(&state, &v, &path)
}

/// v0.45.0 iPad 版：打开（必要时创建）应用容器 Documents/QuestionVault 默认题库。
/// iOS 前端启动时自动调用；桌面无此命令（桌面走 VaultPicker 目录浏览）。
/// iPad：按用户填写的名称在应用文档目录创建并打开题库。
/// 名称同时是文件夹名与注册名；空名称、路径分隔符和同名目录一律拒绝。
#[cfg(target_os = "ios")]
#[tauri::command(async)]
pub fn create_vault_in_documents_cmd(
    state: State<'_, AppState>,
    name: String,
) -> Result<OpenResult, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("题库名称不能为空".into());
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\\') || name.contains(':')
    {
        return Err("题库名称不能包含路径分隔符或冒号".into());
    }
    let docs = vault::default_vault_path()
        .map_err(|e| format!("{e:#}"))?
        .parent()
        .ok_or("无法确定应用文档目录")?
        .to_path_buf();
    let root = docs.join(name);
    if root.exists() {
        return Err(format!("题库「{name}」已存在，请从最近使用的题库中打开或换一个名称"));
    }
    let v = Vault::create(&root).map_err(|e| format!("{e:#}"))?;
    vault::register_vault(name, &v.root).map_err(|e| format!("{e:#}"))?;
    let path = v.root.to_string_lossy().to_string();
    vault::touch_vault(&path).map_err(|e| format!("{e:#}"))?;
    open_vault_inner(&state, &v, &path)
}

/// iPad：启动时打开最近使用/更新的已注册题库；没有可用题库返回 None（停在选择页）。
#[cfg(target_os = "ios")]
#[tauri::command(async)]
pub fn open_last_vault_cmd(state: State<'_, AppState>) -> Result<Option<OpenResult>, String> {
    let vaults = vault::list_vaults().map_err(|e| format!("{e:#}"))?;
    let picked = vaults
        .into_iter()
        .filter(|v| Path::new(&v.path).join("questions").is_dir())
        .max_by(|a, b| {
            let ka = (
                a.last_opened.clone().unwrap_or_default(),
                vault::vault_last_updated(Path::new(&a.path)).unwrap_or_default(),
            );
            let kb = (
                b.last_opened.clone().unwrap_or_default(),
                vault::vault_last_updated(Path::new(&b.path)).unwrap_or_default(),
            );
            ka.cmp(&kb)
        });
    let Some(reg) = picked else {
        // 兼容旧版本：默认题库存在但注册表为空时，仍自动打开。
        let root = vault::default_vault_path().map_err(|e| format!("{e:#}"))?;
        if !root.join("questions").is_dir() {
            return Ok(None);
        }
        let v = Vault::open(&root).map_err(|e| format!("{e:#}"))?;
        vault::register_vault("默认题库（iPad）", &root).map_err(|e| format!("{e:#}"))?;
        let path = root.to_string_lossy().to_string();
        vault::touch_vault(&path).map_err(|e| format!("{e:#}"))?;
        return open_vault_inner(&state, &v, &path).map(Some);
    };
    let v = Vault::open(Path::new(&reg.path)).map_err(|e| format!("{e:#}"))?;
    vault::touch_vault(&reg.path).map_err(|e| format!("{e:#}"))?;
    open_vault_inner(&state, &v, &reg.path).map(Some)
}

#[cfg(target_os = "ios")]
#[tauri::command(async)]
pub fn open_default_vault_cmd(state: State<'_, AppState>) -> Result<OpenResult, String> {
    let root = vault::default_vault_path().map_err(|e| format!("{e:#}"))?;
    // 已存在 questions/ 视为已有题库直接打开；否则在容器内创建（目录不存在或非空但无 questions/ 都会报错，给出可读提示）
    let v = if root.join("questions").is_dir() {
        Vault::open(&root).map_err(|e| format!("{e:#}"))?
    } else {
        if root.exists()
            && fs::read_dir(&root)
                .map_err(|e| format!("{e:#}"))?
                .next()
                .is_some()
        {
            return Err("默认题库目录 Documents/QuestionVault 已存在但不是有效题库（缺少 questions/）。请移除该目录后重开应用。".into());
        }
        Vault::create(&root).map_err(|e| format!("{e:#}"))?
    };
    let path = root.to_string_lossy().to_string();
    let registered = vault::list_vaults()
        .map_err(|e| format!("{e:#}"))?
        .iter()
        .any(|x| x.path == path);
    if !registered {
        vault::register_vault("默认题库（iPad）", &root).map_err(|e| format!("{e:#}"))?;
    }
    vault::touch_vault(&path).map_err(|e| format!("{e:#}"))?;
    open_vault_inner(&state, &v, &path)
}

fn open_vault_inner(state: &State<AppState>, v: &Vault, path: &str) -> Result<OpenResult, String> {
    let lock = VaultLock::acquire(v).map_err(|e| format!("{e:#}"))?;
    let stats = v.scan().map_err(|e| format!("{e:#}"))?;
    let db = v.open_index().map_err(|e| format!("{e:#}"))?;
    // 本地 git 版本记录：打开即确保仓库存在（失败不阻塞打开）。iOS 不编译 git 模块。
    #[cfg(not(target_os = "ios"))]
    let _ = vgit::ensure_repo(&v.root);
    let mut guard = state.current.lock().map_err(|e| e.to_string())?;
    *guard = Some(OpenVault {
        vault: v.clone(),
        _lock: lock,
        db,
    });
    let name = vault::list_vaults()
        .ok()
        .and_then(|vs| vs.into_iter().find(|v| v.path == path).map(|v| v.name))
        .unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string())
        });
    Ok(OpenResult {
        name,
        path: path.into(),
        stats,
    })
}

#[tauri::command]
pub fn close_vault(state: State<AppState>) {
    let mut guard = state.current.lock().unwrap();
    *guard = None;
}

#[tauri::command(async)]
pub fn rescan(state: State<'_, AppState>) -> Result<VaultStats, String> {
    state.with_vault(|v, _| v.scan())
}

#[tauri::command]
pub fn vault_stats(state: State<AppState>) -> Result<VaultStats, String> {
    state.with_vault(|v, _| v.stats())
}

// ---------- 章节目录管理 ----------

#[tauri::command(async)]
pub fn questions_set_chapter(
    state: State<'_, AppState>,
    ids: Vec<String>,
    chapter: Option<String>,
) -> Result<VaultStats, String> {
    state.with_vault(|v, _| {
        let n = chapters::set_questions_chapter(v, &ids, chapter.as_deref())?;
        if n == 0 {
            return Err(anyhow::anyhow!("没有题目被移动"));
        }
        v.stats()
    })
}

#[tauri::command(async)]
pub fn chapter_create(state: State<'_, AppState>, name: String) -> Result<VaultStats, String> {
    state.with_vault(|v, _| {
        chapters::create_chapter(v, &name)?;
        v.stats()
    })
}

#[tauri::command(async)]
pub fn chapter_rename(
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> Result<VaultStats, String> {
    state.with_vault(|v, _| {
        chapters::rename_chapter(v, &from, &to)?;
        v.stats()
    })
}

#[tauri::command(async)]
pub fn chapter_merge(
    state: State<'_, AppState>,
    sources: Vec<String>,
    target: String,
) -> Result<VaultStats, String> {
    state.with_vault(|v, _| {
        chapters::merge_chapters(v, &sources, &target)?;
        v.stats()
    })
}

#[tauri::command(async)]
pub fn chapter_delete(state: State<'_, AppState>, name: String) -> Result<VaultStats, String> {
    state.with_vault(|v, _| {
        chapters::delete_chapter(v, &name)?;
        v.stats()
    })
}

// ---------- 检索与题目 ----------

#[tauri::command]
pub fn search_questions(
    state: State<AppState>,
    query: String,
    filter: SearchFilter,
) -> Result<Vec<QuestionSummary>, String> {
    state.with_vault(|_, db| db.search(&query, &filter))
}

/// v0.42.4 候选题池真实总数：与 search_questions 同一套 WHERE，只取 COUNT（不受 LIMIT 截断）。
#[tauri::command]
pub fn search_questions_count(
    state: State<AppState>,
    query: String,
    filter: SearchFilter,
) -> Result<u32, String> {
    state.with_vault(|_, db| db.search_count(&query, &filter))
}

/// 知识点标签聚合（左栏标签云：全部 frontmatter knowledge 去重计数）。
#[tauri::command]
pub fn knowledge_tags(state: State<AppState>) -> Result<Vec<KnowledgeTag>, String> {
    state.with_vault(|_, db| db.knowledge_tags())
}

/// v0.38.7 题库级自定义来源大类列表（存 .qb/vault.json，跟随题库）。
#[tauri::command]
pub fn vault_source_categories(state: State<AppState>) -> Result<Vec<String>, String> {
    state.with_vault(|v, _| Ok(v.source_categories()))
}

/// 新增一个自定义来源大类；与固定大类/已有自定义重名时不新增也不报错（幂等）。
#[tauri::command]
pub fn vault_source_category_add(
    state: State<AppState>,
    name: String,
) -> Result<Vec<String>, String> {
    state.with_vault(|v, _| {
        let (list, _) = v.add_source_category(&name)?;
        Ok(list)
    })
}

#[tauri::command]
pub fn get_question(state: State<AppState>, id: String) -> Result<Option<QuestionRecord>, String> {
    state.with_vault(|_, db| db.get_question(&id))
}

/// 题目文件夹内的图片文件名列表。
#[tauri::command]
pub fn question_images(state: State<AppState>, id: String) -> Result<Vec<String>, String> {
    state.with_vault(|v, db| {
        let rec = db
            .get_question(&id)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?;
        let dir = v.questions_dir().join(&rec.relpath);
        let dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or(dir);
        let mut names: Vec<String> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                let ext = n.rsplit('.').next().unwrap_or("");
                matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
            })
            .collect();
        names.sort();
        Ok(names)
    })
}

/// 读取题目图片为 base64（前端转 data URL 展示）。
#[tauri::command]
pub fn read_question_asset(
    state: State<AppState>,
    id: String,
    filename: String,
) -> Result<String, String> {
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err("非法文件名".into());
    }
    state.with_vault(|v, db| {
        let rec = db
            .get_question(&id)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?;
        let dir = v.questions_dir().join(&rec.relpath);
        let dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or(dir);
        let bytes = fs::read(dir.join(&filename))?;
        Ok(base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &bytes,
        ))
    })
}

/// 读取待入库题目图片为 base64。inbox 题目未进 SQLite 索引，read_question_asset
/// 按 id 查库会「题目不存在」，这里按 batch + 题目目录直接读文件。
#[tauri::command]
pub fn read_inbox_asset(
    state: State<AppState>,
    batch: String,
    question_id: String,
    filename: String,
) -> Result<String, String> {
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err("非法文件名".into());
    }
    state.with_vault(|v, _| {
        let dir = v.inbox_dir().join(&batch).join(format!("q_{question_id}"));
        let bytes = fs::read(dir.join(&filename))?;
        Ok(base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            &bytes,
        ))
    })
}

/// 编辑器粘贴进来的图片：name = 题目目录内的文件名（imgN.png），data = 标准 base64（无 dataURL 前缀）。
#[derive(Debug, serde::Deserialize)]
pub struct ImageUpload {
    pub name: String,
    pub data: String,
}

/// 把编辑器粘贴的图片写入题目目录；文件名只取 basename 并白名单校验扩展名。
fn write_uploaded_images(dir: &std::path::Path, images: &[ImageUpload]) -> anyhow::Result<()> {
    use base64::Engine;
    for img in images {
        let ext = img.name.rsplit('.').next().unwrap_or("").to_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
            anyhow::bail!("不支持的图片类型：{}", img.name);
        }
        let file_name = img
            .name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("img.png")
            .to_string();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(img.data.trim())
            .map_err(|e| anyhow::anyhow!("图片 {} base64 解码失败：{e}", img.name))?;
        fs::write(dir.join(file_name), bytes)?;
    }
    Ok(())
}

/// 新建题目：生成 UUIDv7 id，写入 questions/<章节>/<id>/question.md 并入库。
/// 与拖拽归类同一规则：章节必须是既有章节（避免新增章节），留空归「未分类」。
/// images = 编辑时从剪贴板粘贴的图片，随题目一并写入题目目录。
#[tauri::command]
pub fn question_create(
    state: State<AppState>,
    mut doc: QuestionDoc,
    images: Option<Vec<ImageUpload>>,
) -> Result<String, String> {
    state.with_vault(|v, db| {
        let id = new_question_id();
        doc.meta.id = id.clone();
        let today = today();
        doc.meta.created = Some(today.clone());
        doc.meta.updated = Some(today);
        // 章节归一化 + 白名单校验（题目或手工空目录至少命中其一）
        doc.meta.chapter = doc
            .meta
            .chapter
            .as_deref()
            .map(pipeline::normalize_chapter)
            .filter(|s| !s.is_empty());
        if let Some(c) = &doc.meta.chapter {
            if !db.chapter_has_questions(c)? && db.chapter_meta_prefix_count(c)? == 0 {
                anyhow::bail!("章节「{c}」不存在：为避免新增章节，已中止");
            }
        }
        let dir_name = chapters::safe_chapter_dir(doc.meta.chapter.as_deref().unwrap_or("未分类"));
        let dir = v.questions_dir().join(&dir_name).join(&id);
        fs::create_dir_all(&dir)?;
        if let Some(imgs) = images.as_deref().filter(|x| !x.is_empty()) {
            write_uploaded_images(&dir, imgs)?;
        }
        fs::write(dir.join("question.md"), frontmatter::render_question(&doc))?;
        let relpath = format!("{dir_name}/{id}/question.md");
        db.upsert_question(&relpath, &doc)?;
        Ok(id)
    })
}

/// 更新题目（编辑 frontmatter/正文后回写文件并重建索引）。
/// 章节变化时先按「只进既有章节」规则搬移文件夹，再回写全文。
#[tauri::command]
pub fn update_question(
    state: State<AppState>,
    id: String,
    mut doc: QuestionDoc,
    images: Option<Vec<ImageUpload>>,
) -> Result<(), String> {
    state.with_vault(|v, db| {
        let rec = db
            .get_question(&id)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?;
        // 章节归一化；None/空 → 未分类
        doc.meta.chapter = doc
            .meta
            .chapter
            .as_deref()
            .map(pipeline::normalize_chapter)
            .filter(|s| !s.is_empty());
        let old_chapter = rec
            .doc
            .meta
            .chapter
            .clone()
            .unwrap_or_else(|| "未分类".into());
        let new_chapter = doc.meta.chapter.clone().unwrap_or_else(|| "未分类".into());
        if old_chapter != new_chapter {
            chapters::set_questions_chapter(
                v,
                std::slice::from_ref(&id),
                doc.meta.chapter.as_deref(),
            )?;
        }
        let rec = db
            .get_question(&id)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?;
        let path = v.questions_dir().join(&rec.relpath);
        if let Some(imgs) = images.as_deref().filter(|x| !x.is_empty()) {
            write_uploaded_images(
                path.parent()
                    .ok_or_else(|| anyhow::anyhow!("题目路径异常"))?,
                imgs,
            )?;
        }
        fs::write(&path, frontmatter::render_question(&doc))?;
        db.upsert_question(&rec.relpath, &doc)?;
        Ok(())
    })
}

/// 批量修改一组题目的 frontmatter（来源/难度/题型 设置或清除、去除分值信息）。
/// 返回实际改动的题数；自定义来源顺手记入常用来源列表。
#[tauri::command(async)]
pub fn batch_edit_questions(
    state: State<'_, AppState>,
    ids: Vec<String>,
    op: quizvault_core::model::BatchEditOp,
) -> Result<u32, String> {
    if ids.is_empty() {
        return Err("请先勾选要修改的题目".into());
    }
    let n = state.with_vault(|v, db| v.batch_edit(db, &ids, &op))?;
    if let Some(s) = &op.set_source {
        state.remember_source(s);
    }
    Ok(n)
}

#[tauri::command]
pub fn delete_question(state: State<AppState>, id: String) -> Result<(), String> {
    state.with_vault(|v, db| {
        let rec = db
            .get_question(&id)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?;
        let path = v.questions_dir().join(&rec.relpath);
        if let Some(dir) = path.parent() {
            fs::remove_dir_all(dir)?;
        }
        db.remove_by_relpath(&rec.relpath)?;
        Ok(())
    })
}

// ---------- AI 导入 ----------

/// 目录规范化：去空白、去重、逐条校验；返回 None 表示没有可用目录。
fn normalize_chapters(chapters: Option<Vec<String>>) -> Option<Vec<String>> {
    let out: Vec<String> = chapters
        .unwrap_or_default()
        .into_iter()
        .map(|raw| {
            raw.trim()
                .trim_matches(|ch: char| matches!(ch, '/' | '\\'))
                .trim()
                .to_string()
        })
        .filter(|name| !name.is_empty())
        .fold(Vec::new(), |mut acc, name| {
            if !acc.iter().any(|x| x == &name) {
                acc.push(name);
            }
            acc
        });
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 预建空章节目录，使章节树立刻可见。
fn create_chapter_meta(state: &AppState, chapters: &Option<Vec<String>>) -> Result<(), String> {
    if let Some(list) = chapters {
        state.with_vault(|v, _| {
            let db = v.open_index()?;
            for name in list {
                db.create_chapter_meta(name)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// 一个导入执行单元：输入 + 该批的强制章节。
/// 普通导入只有一组（force_chapter=None）；「按目录结构归纳」时每个子文件夹一组。
struct SpawnGroup {
    input: ImportInput,
    force_chapter: Option<String>,
}

/// 启动导入任务（后台线程），返回 job_id；进度通过事件推送：
/// - "import-progress": ImportProgress
/// - "import-done": { ok, report?, error? }
/// cleanup：导入结束后要删除的临时目录（粘贴导入用），普通导入传 None。
fn spawn_import_job(
    app: AppHandle,
    state: &AppState,
    jobs: Vec<SpawnGroup>,
    chapters: Option<Vec<String>>,
    source: Option<String>,
    source_detail: Option<String>,
    screen_exercises: bool,
    // v0.23.0 不导入例题
    skip_examples: bool,
    cleanup: Option<PathBuf>,
) -> Result<String, String> {
    let cfg = state.llm_cfg()?;
    let job_id = new_question_id()[..8].to_string();
    let job_id2 = job_id.clone();
    let vault = state.with_vault(|v, _| Ok(v.clone()))?;
    // OCR 通道：云服务 / 本地 PaddleOCR 服务（自动拉起）/ 视觉大模型
    let ocr_cfg = state.ocr_cfg();
    let ocr_mode = match ocr_cfg.mode.as_str() {
        "paddle" => pipeline::OcrMode::Paddle {
            url: state.ensure_ocr()?,
        },
        "paddle_cloud" => pipeline::OcrMode::PaddleCloud {
            api_url: ocr_cfg.cloud_api_url.clone().unwrap_or_default(),
            token: ocr_cfg.cloud_token.clone().unwrap_or_default(),
        },
        _ => pipeline::OcrMode::VisionLlm,
    };
    // 新任务开始前清掉上次的中断/暂停信号
    state
        .import_cancel
        .store(false, std::sync::atomic::Ordering::SeqCst);
    state
        .import_pause
        .store(false, std::sync::atomic::Ordering::SeqCst);
    let app2 = app.clone();
    let cancel = state.import_cancel.clone();
    let pause = state.import_pause.clone();
    std::thread::spawn(move || {
        let total_groups = jobs.len();
        // 导入自动提交已移除（v0.26.3）：提交发生在「确认入库」时
        // 按组顺序执行；多组（目录结构导入）时进度消息带组前缀
        let mut merged: Option<pipeline::ImportReport> = None;
        let mut first_err: Option<String> = None;
        for (gi, group) in jobs.iter().enumerate() {
            let prefix = if total_groups > 1 {
                format!(
                    "【组 {}/{} · {}】",
                    gi + 1,
                    total_groups,
                    group.force_chapter.as_deref().unwrap_or("根目录")
                )
            } else {
                String::new()
            };
            let app_emit = app.clone();
            let job_id3 = job_id2.clone();
            let prefix_msg = prefix.clone();
            let on_progress = move |mut p: ImportProgress| {
                if !prefix_msg.is_empty() {
                    p.message = format!("{}{}", prefix_msg, p.message);
                }
                p.job_id = job_id3.clone();
                let _ = app_emit.emit("import-progress", p);
            };
            // 强制章节时不再注入章节白名单（章节由目录结构决定）
            let ch = if group.force_chapter.is_some() {
                None
            } else {
                chapters.clone()
            };
            let result = match &group.input {
                pipeline::ImportInput::Tex(p) => pipeline::run_latex_import(
                    &job_id2,
                    &vault,
                    &cfg,
                    p,
                    skip_examples,
                    &cancel,
                    &pause,
                    ch,
                    source.clone(),
                    source_detail.clone(),
                    group.force_chapter.clone(),
                    on_progress,
                ),
                _ => pipeline::run_import(
                    &job_id2,
                    &vault,
                    &cfg,
                    &group.input,
                    &ocr_mode,
                    screen_exercises,
                    skip_examples,
                    &cancel,
                    &pause,
                    ch,
                    source.clone(),
                    source_detail.clone(),
                    group.force_chapter.clone(),
                    on_progress,
                ),
            };
            match result {
                Ok(report) => match &mut merged {
                    Some(m) => {
                        m.pages += report.pages;
                        m.questions += report.questions;
                        m.duplicates += report.duplicates;
                        m.errors.extend(report.errors);
                    }
                    None => merged = Some(report),
                },
                Err(e) => {
                    let msg = format!("{e:#}");
                    if msg == pipeline::CANCEL_MSG {
                        // 中断：保留已有成果，停止后续组
                        break;
                    }
                    // 单组失败不拖垮其余组：记入错误继续
                    if let Some(m) = &mut merged {
                        m.errors.push(format!("{}{}", prefix, msg));
                    } else {
                        first_err = Some(msg);
                        break;
                    }
                }
            }
        }
        let result = match (merged, first_err) {
            (Some(m), _) => Ok(m),
            (None, Some(e)) => Err(anyhow::anyhow!(e)),
            (None, None) => Err(anyhow::anyhow!("没有可导入的内容")),
        };
        // v0.26.3：导入本身不再提交 git——待入库只是草稿队列；真正改变题库内容
        // 的时机是「确认入库」，提交挪到 accept_inbox / inbox_accept_batch 里做。
        // 粘贴导入的临时图片目录：管线已把需要的图复制进 inbox，源目录删除
        if let Some(dir) = cleanup {
            let _ = fs::remove_dir_all(dir);
        }
        match result {
            Ok(report) => {
                let _ = app2.emit(
                    "import-done",
                    json!({ "ok": true, "report": serde_json::to_value(report).unwrap() }),
                );
            }
            Err(e) => {
                let msg = format!("{e:#}");
                // 中断与失败区分：前端按"已中断"展示，不当作错误
                let cancelled = msg == pipeline::CANCEL_MSG;
                let _ = app2.emit(
                    "import-done",
                    json!({ "ok": false, "cancelled": cancelled, "error": msg }),
                );
            }
        }
    });
    Ok(job_id)
}

/// 递归收集文件夹下的图片与 .tex 文件，按相对子目录分组。
/// 返回 (章节路径, 图片文件, tex 文件)：子目录路径用 "/" 连接即章节路径；根目录文件章节为 None。
fn collect_by_structure(
    root: &Path,
) -> Result<Vec<(Option<String>, Vec<PathBuf>, Vec<PathBuf>)>, String> {
    fn walk(
        dir: &Path,
        rel: &Path,
        out: &mut Vec<(Option<String>, Vec<PathBuf>, Vec<PathBuf>)>,
    ) -> std::result::Result<(), String> {
        let rd =
            fs::read_dir(dir).map_err(|e| format!("读取目录失败（{}）：{e:#}", dir.display()))?;
        let mut imgs = Vec::new();
        let mut texs = Vec::new();
        let mut subdirs = Vec::new();
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                subdirs.push(p);
            } else if let Some(ext) = p.extension().and_then(|x| x.to_str()) {
                let ext = ext.to_lowercase();
                if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                    imgs.push(p);
                } else if ext == "tex" {
                    texs.push(p);
                }
            }
        }
        if !imgs.is_empty() || !texs.is_empty() {
            let chapter = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            let chapter = if chapter.is_empty() {
                None
            } else {
                Some(chapter)
            };
            out.push((chapter, imgs, texs));
        }
        for d in subdirs {
            walk(
                &d,
                &rel.join(d.file_name().ok_or_else(|| "非法子目录名".to_string())?)
                    .as_path(),
                out,
            )?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, Path::new(""), &mut out)?;
    // 章节排序：根目录(None) 最后，保证有明确章节的组先处理
    out.sort_by_key(|(c, _, _)| c.clone().unwrap_or_else(|| "\u{10FFFF}".into()));
    Ok(out)
}

/// 启动导入任务（后台线程），返回 job_id；进度通过事件推送：
/// - "import-progress": ImportProgress
/// - "import-done": { ok, report?, error? }
#[tauri::command(async)]
pub fn import_start(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    page_ranges: Option<String>,
    screen_exercises: Option<bool>,
    // 本书目录（可选）：预先登记的章节路径列表，AI 只能把题目归入这些章节
    chapters: Option<Vec<String>>,
    // 题目来源（导入页必填）：教科书/习题集/网络资源/试卷/竞赛/自拟题目/其它
    source: Option<String>,
    // 来源详细说明（除「其它」外前端强制必填）：书名/年代/赛事等
    source_detail: Option<String>,
    // 按目录结构归纳章节：所选文件夹的子文件夹名 = 章节（根目录文件仍走目录白名单）
    by_structure: Option<bool>,
    // 按题库现有章节分类：把当前 vault 全部既有章节并入白名单（v0.19.0）
    by_vault_chapters: Option<bool>,
    // v0.23.0 不导入例题：分段阶段排除讲解性例题（LLM 识别 + 题号规则兜底）
    skip_examples: Option<bool>,
) -> Result<String, String> {
    let mut chapters = normalize_chapters(chapters);
    // 「其它」里自填的来源记入设置，下次直接可选
    if let Some(s) = &source {
        state.remember_source(s);
    }
    // v0.19.0：按题库现有章节分类——打开索引读出全部既有章节（含手工建的空章节），
    // 与「本书目录」合并成白名单：AI 只能把新题归入这些既有章节，不新建
    if by_vault_chapters.unwrap_or(false) {
        let existing = state.with_vault(|v, _| {
            let db = v.open_index()?;
            Ok(db
                .chapters()?
                .into_iter()
                .map(|c| c.chapter)
                .collect::<Vec<_>>())
        })?;
        let mut all: Vec<String> = chapters.clone().unwrap_or_default();
        for c in existing {
            if !all.contains(&c) {
                all.push(c);
            }
        }
        chapters = if all.is_empty() { None } else { Some(all) };
    }
    let input_path = PathBuf::from(&path);
    let pages = page_ranges
        .as_deref()
        .map(pipeline::parse_page_ranges)
        .transpose()
        .map_err(|e| format!("{e:#}"))?
        .flatten();
    let screen_exercises = screen_exercises.unwrap_or(true);
    let skip_examples = skip_examples.unwrap_or(false);

    // 按目录结构导入：递归收集，按子文件夹分组，每组强制章节
    if by_structure.unwrap_or(false) {
        if !input_path.is_dir() {
            return Err("按目录结构归纳需要选择文件夹（PDF / 单个 .tex 没有目录结构）".into());
        }
        let groups = collect_by_structure(&input_path)?;
        if groups.is_empty() {
            return Err("所选文件夹（含子文件夹）中没有图片或 .tex 文件".into());
        }
        // 目录里出现的章节预先登记（chapter_meta），导入完成即出现在左栏
        let derived: Vec<String> = groups.iter().filter_map(|(c, _, _)| c.clone()).collect();
        if !derived.is_empty() {
            let mut all: Vec<String> = chapters.clone().unwrap_or_default();
            for c in &derived {
                if !all.contains(c) {
                    all.push(c.clone());
                }
            }
            chapters = Some(all);
        }
        create_chapter_meta(&state, &chapters)?;
        let mut jobs = Vec::new();
        for (chapter, mut imgs, texs) in groups {
            imgs.sort();
            if !imgs.is_empty() {
                jobs.push(SpawnGroup {
                    input: ImportInput::Images(imgs),
                    force_chapter: chapter.clone(),
                });
            }
            // 子文件夹里的每个 .tex 单独一批（同章节）
            for t in texs {
                jobs.push(SpawnGroup {
                    input: ImportInput::Tex(t),
                    force_chapter: chapter.clone(),
                });
            }
        }
        return spawn_import_job(
            app,
            &state,
            jobs,
            chapters,
            source,
            source_detail,
            screen_exercises,
            skip_examples,
            None,
        );
    }

    create_chapter_meta(&state, &chapters)?;
    let is_tex_dir = |p: &PathBuf| {
        p.is_dir()
            && fs::read_dir(p)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("tex"))
                })
                .unwrap_or(false)
    };
    let input = if is_tex_dir(&input_path) {
        ImportInput::Tex(input_path)
    } else if input_path.is_dir() {
        let mut imgs: Vec<PathBuf> = fs::read_dir(&input_path)
            .map_err(|e| format!("{e:#}"))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
                matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif") && p.is_file()
            })
            .collect();
        imgs.sort();
        if imgs.is_empty() {
            return Err("所选文件夹中没有 .tex、PDF 或图片".into());
        }
        ImportInput::Images(imgs)
    } else if path.to_lowercase().ends_with(".pdf") {
        ImportInput::Pdf {
            path: input_path,
            pages,
        }
    } else if path.to_lowercase().ends_with(".tex") {
        ImportInput::Tex(input_path)
    } else {
        return Err("请选择 PDF、.tex 文件，或图片/.tex 文件夹".into());
    };

    spawn_import_job(
        app,
        &state,
        vec![SpawnGroup {
            input,
            force_chapter: None,
        }],
        chapters,
        source,
        source_detail,
        screen_exercises,
        skip_examples,
        None,
    )
}

/// 前端剪贴板里的一张图片（DataURL 去掉前缀后的 base64 + 扩展名）。
#[derive(serde::Deserialize)]
pub struct PastedImage {
    pub b64: String,
    pub ext: String,
}

/// 粘贴图片导入：把剪贴板截图（base64）写入 vault 临时目录后走图片导入管线。
/// 与 import_start 相同的参数语义（来源必填在前端校验）；导入结束后临时目录自动删除。
#[tauri::command(async)]
pub fn import_paste(
    app: AppHandle,
    state: State<'_, AppState>,
    images: Vec<PastedImage>,
    screen_exercises: Option<bool>,
    // v0.23.0 不导入例题
    skip_examples: Option<bool>,
    chapters: Option<Vec<String>>,
    source: Option<String>,
    source_detail: Option<String>,
) -> Result<String, String> {
    use base64::Engine;
    if images.is_empty() {
        return Err("剪贴板中没有图片".into());
    }
    if images.len() > 64 {
        return Err("一次最多粘贴 64 张图片".into());
    }
    let chapters = normalize_chapters(chapters);
    create_chapter_meta(&state, &chapters)?;
    // 「其它」里自填的来源记入设置，下次直接可选
    if let Some(s) = &source {
        state.remember_source(s);
    }
    // vault 路径短暂上锁取出；文件写入在锁外进行
    let vault = state.with_vault(|v, _| Ok(v.clone()))?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let dir = vault.meta_dir().join("paste").join(format!("paste-{ts}"));
    fs::create_dir_all(&dir).map_err(|e| format!("{e:#}"))?;
    let mut paths = Vec::new();
    for (i, img) in images.iter().enumerate() {
        let ext = match img.ext.as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpg",
            "webp" => "webp",
            "gif" => "gif",
            other => return Err(format!("不支持的图片格式：{other}")),
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(img.b64.as_bytes())
            .map_err(|e| format!("图片数据解码失败：{e}"))?;
        if bytes.is_empty() {
            return Err("图片数据为空".into());
        }
        if bytes.len() > 30 * 1024 * 1024 {
            return Err("单张图片超过 30MB".into());
        }
        let p = dir.join(format!("pasted-{:03}.{ext}", i + 1));
        fs::write(&p, &bytes).map_err(|e| format!("{e:#}"))?;
        paths.push(p);
    }
    spawn_import_job(
        app,
        &state,
        vec![SpawnGroup {
            input: ImportInput::Images(paths),
            force_chapter: None,
        }],
        chapters,
        source,
        source_detail,
        screen_exercises.unwrap_or(true),
        skip_examples.unwrap_or(false),
        Some(dir),
    )
}

/// 拖拽进导入页的一张图片：文件路径读出的 base64、规范化扩展名与文件名。
#[derive(serde::Serialize)]
pub struct DroppedImageFile {
    pub b64: String,
    pub ext: String,
    pub name: String,
}

/// 拖动图片到导入页：按路径读取图片文件（只收 png / jpeg / webp / gif），
/// 交给前端暂存为缩略图；真正导入仍走 import_paste。
#[tauri::command(async)]
pub fn read_image_file(path: String) -> Result<DroppedImageFile, String> {
    use base64::Engine;
    let p = PathBuf::from(&path);
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let ext = match p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "png",
        Some("jpg") | Some("jpeg") => "jpeg",
        Some("webp") => "webp",
        Some("gif") => "gif",
        _ => return Err(format!("只支持图片文件（png / jpeg / webp / gif）：{name}")),
    };
    let meta = fs::metadata(&p).map_err(|e| format!("无法读取图片 {name}：{e}"))?;
    if !meta.is_file() {
        return Err(format!("不是图片文件：{name}"));
    }
    if meta.len() > 30 * 1024 * 1024 {
        return Err(format!("图片 {name} 超过 30MB"));
    }
    let bytes = fs::read(&p).map_err(|e| format!("无法读取图片 {name}：{e}"))?;
    Ok(DroppedImageFile {
        b64: base64::engine::general_purpose::STANDARD.encode(bytes),
        ext: ext.to_string(),
        name,
    })
}

/// 中断正在运行的导入任务（页/题粒度上尽快停止，中断前的成果保留在待确认队列）。
/// 暂停中点中断会先解除暂停，让管线的等待循环看到中断信号。
#[tauri::command(async)]
pub fn import_cancel(state: State<'_, AppState>) -> Result<(), String> {
    state
        .import_cancel
        .store(true, std::sync::atomic::Ordering::SeqCst);
    state
        .import_pause
        .store(false, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// 暂停正在运行的导入任务（当前页/题处理完后停住，可随时恢复继续）。
#[tauri::command(async)]
pub fn import_pause(state: State<'_, AppState>) -> Result<(), String> {
    state
        .import_pause
        .store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// 恢复已暂停的导入任务，从暂停处继续处理。
#[tauri::command(async)]
pub fn import_resume(state: State<'_, AppState>) -> Result<(), String> {
    state
        .import_pause
        .store(false, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn list_inbox(state: State<AppState>) -> Result<Vec<pipeline::InboxItem>, String> {
    state.with_vault(|v, _| pipeline::list_inbox(v))
}

#[tauri::command]
pub fn accept_inbox(
    state: State<AppState>,
    app: tauri::AppHandle,
    batch: String,
    question_id: String,
    chapter: Option<String>,
) -> Result<(), String> {
    state.with_vault(|v, db| {
        let dst = pipeline::accept_inbox_item(v, &batch, &question_id, chapter.as_deref())?;
        // 单独索引新题，避免全量重扫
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
    })?;
    // v0.26.3：题目真正入库才记录版本（导入本身不再提交 git）
    commit_vault_git(&state, &app, "确认入库 1 题".into());
    Ok(())
}

/// 入库后的统一 git 提交：有改动才提交，并广播 git-commit 事件刷新版本历史界面。
/// iOS 为空实现（iPad 版 v1 无版本历史；写操作照常落盘，仅不自动提交）。
#[cfg(not(target_os = "ios"))]
fn commit_vault_git(state: &State<AppState>, app: &tauri::AppHandle, message: String) {
    let root = state.with_vault(|v, _| Ok(v.root.clone()));
    if let Ok(root) = root {
        if let Ok(Some(short)) = vgit::commit_all(&root, &message) {
            let _ = app.emit("git-commit", json!({ "short": short, "message": message }));
        }
    }
}

#[cfg(target_os = "ios")]
fn commit_vault_git(_state: &State<AppState>, _app: &tauri::AppHandle, _message: String) {}

#[tauri::command]
pub fn discard_inbox(
    state: State<AppState>,
    batch: String,
    question_id: String,
) -> Result<(), String> {
    state.with_vault(|v, _| pipeline::discard_inbox_item(v, &batch, &question_id))
}

/// 待确认队列的批量操作目标（batch + question_id 对）。
#[derive(serde::Deserialize)]
pub struct InboxRef {
    pub batch: String,
    pub question_id: String,
}

/// 批量收入所选题目进题库：逐题移动并重建索引，返回实际收入题数。
/// v0.26.3：仅在确有题目入库时提交一次 git，而非每次导入。
#[tauri::command]
pub fn inbox_accept_batch(
    state: State<AppState>,
    app: tauri::AppHandle,
    refs: Vec<InboxRef>,
) -> Result<u32, String> {
    let n = state.with_vault(|v, db| {
        let mut n = 0u32;
        for r in &refs {
            let Ok(dst) = pipeline::accept_inbox_item(v, &r.batch, &r.question_id, None) else {
                continue;
            };
            n += 1;
            // 与 accept_inbox 相同：单独索引新题，避免全量重扫
            let relpath = dst
                .strip_prefix(v.questions_dir())
                .map(|p| p.join("question.md"))
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if relpath.is_empty() {
                continue;
            }
            if let Ok(text) = fs::read_to_string(dst.join("question.md")) {
                if let Ok(doc) = frontmatter::parse_question(&text) {
                    let _ = db.upsert_question(&relpath, &doc);
                }
            }
        }
        Ok(n)
    })?;
    if n > 0 {
        commit_vault_git(&state, &app, format!("确认入库 {n} 题"));
    }
    Ok(n)
}

/// 批量删除所选题目（原始转写一并删除），返回实际删除题数。
#[tauri::command]
pub fn inbox_discard_batch(state: State<AppState>, refs: Vec<InboxRef>) -> Result<u32, String> {
    state.with_vault(|v, _| {
        let mut n = 0u32;
        for r in &refs {
            if pipeline::discard_inbox_item(v, &r.batch, &r.question_id).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    })
}

/// 读取待确认队列中某题的完整 question.md（预览用）。
#[tauri::command]
pub fn read_inbox_question(
    state: State<AppState>,
    batch: String,
    question_id: String,
) -> Result<String, String> {
    state.with_vault(|v, _| {
        let md = v
            .inbox_dir()
            .join(&batch)
            .join(format!("q_{question_id}"))
            .join("question.md");
        Ok(fs::read_to_string(md)?)
    })
}

/// 更新待确认队列中某题（v0.40.9 起与题库编辑器同一 UI/保存逻辑）：
/// 入参是解析后的 QuestionDoc（不是原文），用题库同款 render_question 回写，
/// 保证格式约定不被破坏；编辑期间粘贴的图片写入题目目录；inbox 未进索引，写完无需重建。
#[tauri::command]
pub fn update_inbox_question(
    state: State<AppState>,
    batch: String,
    question_id: String,
    doc: QuestionDoc,
    images: Option<Vec<ImageUpload>>,
) -> Result<(), String> {
    state.with_vault(|v, _| {
        let dir = v.inbox_dir().join(&batch).join(format!("q_{question_id}"));
        if !dir.join("question.md").is_file() {
            anyhow::bail!("该题已不在待入库队列（可能已被收入或删除）");
        }
        if let Some(imgs) = images.as_deref().filter(|x| !x.is_empty()) {
            write_uploaded_images(&dir, imgs)?;
        }
        fs::write(dir.join("question.md"), frontmatter::render_question(&doc))?;
        Ok(())
    })
}

/// 待入库题目目录内的图片文件名列表（编辑器粘贴图片时顺延 imgN 编号用）。
#[tauri::command]
pub fn inbox_images(
    state: State<AppState>,
    batch: String,
    question_id: String,
) -> Result<Vec<String>, String> {
    state.with_vault(|v, _| {
        let dir = v.inbox_dir().join(&batch).join(format!("q_{question_id}"));
        let mut names: Vec<String> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| {
                let ext = n.rsplit('.').next().unwrap_or("");
                matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
            })
            .collect();
        names.sort();
        Ok(names)
    })
}

/// PDF 总页数：供导入页「页码范围」提示与越界校验（复用 poppler 的 pdfinfo，
/// 与拆页用的 pdftoppm 同套件；打包 App 同样走 find_bin 定位）。
#[tauri::command]
pub fn pdf_page_count(path: String) -> Result<u32, String> {
    let pdfinfo = quizvault_core::bins::find_bin("pdfinfo").ok_or_else(|| {
        "找不到 pdfinfo（poppler 未安装）。Mac 请先运行：brew install poppler".to_string()
    })?;
    let out = std::process::Command::new(&pdfinfo)
        .arg(&path)
        .output()
        .map_err(|e| format!("调用 pdfinfo 失败:{e}"))?;
    if !out.status.success() {
        return Err("pdfinfo 解析失败（文件可能不是有效 PDF）".into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Pages:") {
            return rest
                .trim()
                .parse::<u32>()
                .map_err(|e| format!("解析 pdfinfo 输出失败：{e}"));
        }
    }
    Err("pdfinfo 输出中没有 Pages 字段".into())
}

// ---------- 组卷导出 ----------

#[tauri::command]
pub fn create_exam(
    state: State<AppState>,
    name: String,
    question_ids: Vec<String>,
    scores: Option<Vec<String>>,
) -> Result<ExamSpec, String> {
    state.with_vault(|v, db| {
        let spec = ExamSpec {
            id: new_question_id(),
            name,
            question_ids,
            created: today(),
            scores: scores.unwrap_or_default(),
            out_dir: None,
            overrides: Default::default(),
            template: None,
        };
        db.save_exam(&spec)?;
        let _ = v;
        Ok(spec)
    })
}

/// 范围抽题（组卷工作台）：目录圈定范围 + 过滤条件，在范围内随机抽 count 道。
/// 候选池用 db.search 按 scope/过滤条件查出（章节前缀匹配在 SQL 层完成）。
#[tauri::command]
pub fn exam_draw_scope(
    state: State<AppState>,
    req: ScopeDrawRequest,
) -> Result<ComposeResult, String> {
    state.with_vault(|_, db| {
        let pool = db.search(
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
        )?;
        let used = if req.exclude_used {
            db.used_question_ids()?
        } else {
            Default::default()
        };
        Ok(compose::draw_from_scope(&pool, &used, &req))
    })
}

#[tauri::command]
pub fn list_exams(state: State<AppState>) -> Result<Vec<ExamSpec>, String> {
    state.with_vault(|_, db| db.list_exams())
}

#[tauri::command]
pub fn delete_exam(state: State<AppState>, id: String) -> Result<(), String> {
    state.with_vault(|_, db| db.delete_exam(&id))
}

#[tauri::command(async)]
pub fn export_exam_cmd(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    exam_id: String,
    with_answers: bool,
    out_dir: Option<String>,
    template: Option<String>,
) -> Result<String, String> {
    // v0.20.0：锁内只生成 .tex 并取输出目录，tectonic 编译放到后台线程——
    // tectonic 最长可跑 60s，若在全局锁内同步执行会冻结整个应用（搜索/组卷全卡）。
    // v0.29.0：out_dir 前端指定落盘目录（None = 本卷自定义目录 = vault 的 exams/）。
    // v0.30.0：template 为用户模板名（vault templates/ 下，None = 内置模版）；
    // PDF 编译进 <目录>/<试卷名>/output/，完成后发 exam-export-done 事件把结果推给前端。
    let custom = out_dir
        .filter(|s| !s.trim().is_empty())
        .map(std::path::PathBuf::from);
    let template_name = template.filter(|s| !s.trim().is_empty());
    // v0.46.0 GFM 能力矩阵对账的导出警告（随 exam-export-done 推给前端展示）
    let mut warnings: Vec<String> = Vec::new();
    let (tex_path, pdf_dir, exam_name) = state.with_vault(|v, _| {
        let mode = if with_answers { ExamMode::WithAnswers } else { ExamMode::QuestionsOnly };
        // 读本卷自定义输出目录（前端未传时兜底）
        let effective = custom.clone().or_else(|| {
            v.open_index().ok()
                .and_then(|db| db.list_exams().ok())
                .and_then(|exams| exams.into_iter().find(|e| e.id == exam_id))
                .and_then(|e| e.out_dir)
                .map(std::path::PathBuf::from)
        });
        // v0.37.0：先幂等迁移旧版平铺存储（templates/<名>.tex → templates/<名>/main.tex）
        export::migrate_templates(&v.templates_dir());
        let tpl_text = template_name.as_deref().and_then(|n| {
            std::fs::read_to_string(export::template_main_tex(&v.templates_dir(), n)).ok()
        });
        // v0.36.7：点名的模版文件读不到时直接报错，不再静默回退内置模版——
        // 静默回退会让「明明选了模版却导出成 ctexart 默认卷」这类问题无从排查
        // （典型场景：localStorage 记忆了另一个 vault 的模版名）。
        if template_name.is_some() && tpl_text.is_none() {
            anyhow::bail!(
                "找不到模版「{}」（vault 的 templates/{}/main.tex 不存在或不可读）；请到 设置 → 模版 重新上传，或改选内置默认模版",
                template_name.as_deref().unwrap_or_default(),
                template_name.as_deref().unwrap_or_default(),
            );
        }
        let path = export::export_exam(v, &exam_id, mode, effective.as_deref(), tpl_text.as_deref(), &mut warnings)?;
        // v0.36.0 自定义模板的附属文件（.cls/.sty/.bst）展开到试卷目录，
        // tectonic 编译时才能找到 \documentclass{自定义类}
        if let Some(name) = template_name.as_deref() {
            if let Some(parent) = path.parent() {
                let _ = export::stage_template_aux(&export::template_dir(&v.templates_dir(), name), parent);
            }
        }
        let exam_dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| v.exams_dir());
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| exam_id.clone());
        Ok((path, exam_dir.join("output"), name))
    })?;
    let tex = tex_path.to_string_lossy().to_string();
    let exam_id2 = exam_id.clone();
    std::thread::spawn(move || {
        let report = export::compile_tex_pdf(&tex_path, &pdf_dir);
        let _ = app.emit(
            "exam-export-done",
            serde_json::json!({
                "exam_id": exam_id2,
                "name": exam_name,
                "ok": report.ok,
                "message": report.message,
                "pdf_path": report.pdf_path,
                "warnings": warnings,
            }),
        );
    });
    Ok(tex)
}

// ---------- LaTeX 导出模板（v0.30.0） ----------

/// 列出 vault templates/ 下的用户模版（每套一个文件夹，v0.37.0），及样张是否已生成。
/// 首次列出时自动把旧版平铺存储（<名>.tex / <名>.png / <名>.__aux__.*）迁进文件夹。
#[tauri::command]
pub fn template_list(state: State<'_, AppState>) -> Result<Vec<TemplateInfo>, String> {
    state.with_vault(|v, _| {
        let dir = v.templates_dir();
        export::migrate_templates(&dir);
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_dir() {
                    continue;
                }
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if !p.join("main.tex").is_file() {
                    continue;
                }
                // v0.38.7 自愈：样张在、缩略图不在（上次生成失败/被打断）时，刷新列表即重试生成，
                // 让「缩略图生成中…（列表刷新后可见）」的提示名副其实
                let has_pdf = p.join("sample.pdf").exists();
                let mut has_preview = p.join("preview.png").exists();
                if has_pdf && !has_preview {
                    has_preview = export::template_preview_png(&p);
                }
                out.push(TemplateInfo {
                    has_pdf,
                    has_preview,
                    aux: export::template_aux_list_dir(&p)
                        .into_iter()
                        .map(|(_, orig)| orig)
                        .collect(),
                    name,
                });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    })
}

/// v0.31.0 模板通配符体检：解析 templates/<name>/main.tex，归类其中出现的通配符
/// （文档级 / 题目级 / 段标记 / 未识别），供模版管理 UI 展示。
#[tauri::command]
pub fn template_wildcards(
    state: State<'_, AppState>,
    name: String,
) -> Result<WildcardReport, String> {
    state.with_vault(|v, _| {
        let text = std::fs::read_to_string(export::template_main_tex(&v.templates_dir(), &name))
            .map_err(|e| anyhow::anyhow!("读取模板失败:{e}"))?;
        Ok(export::detect_wildcards(&text))
    })
}

/// v0.31.2 模板样张首页缩略图（base64 PNG，v0.37.0 起为模板文件夹内 preview.png）。
/// 重新上传/重新编译后会自动重新生成。
#[tauri::command]
pub fn template_preview(
    state: State<'_, AppState>,
    name: String,
) -> Result<Option<String>, String> {
    state.with_vault(|v, _| {
        let p = export::template_dir(&v.templates_dir(), &name).join("preview.png");
        if !p.exists() {
            return Ok(None);
        }
        use base64::Engine;
        let bytes = std::fs::read(&p).map_err(|e| anyhow::anyhow!("读取缩略图失败：{e}"))?;
        Ok(Some(
            base64::engine::general_purpose::STANDARD.encode(bytes),
        ))
    })
}

/// v0.31.2 导出页内嵌预览：读生成的 .tex 源码。
#[tauri::command]
pub fn export_tex_source(path: String) -> Result<String, String> {
    export::read_tex_source(std::path::Path::new(&path)).map_err(|e| e.to_string())
}

/// v0.38.3 导出页「编译」按钮：把编辑缓冲写回 .tex，并重新编译 PDF。
/// 与 export_exam_cmd 一样把 tectonic 放到后台线程，完成后发 tex-compile-done
/// 事件（独立于 exam-export-done，不受前端按 exam_id 过滤影响）。
#[tauri::command(async)]
pub fn compile_tex_cmd(
    app: tauri::AppHandle,
    path: String,
    content: String,
) -> Result<String, String> {
    let tex_path = std::path::PathBuf::from(&path);
    export::write_tex_source(&tex_path, &content).map_err(|e| e.to_string())?;
    // PDF 产物目录与整卷导出一致：<卷目录>/output/
    let pdf_dir = tex_path
        .parent()
        .map(|p| p.join("output"))
        .unwrap_or_else(|| std::path::PathBuf::from("output"));
    // path 要在闭包外返回，这里克隆一份给闭包（String 非 Copy，move 闭包会拿走所有权）
    let path_for_emit = path.clone();
    std::thread::spawn(move || {
        let report = export::compile_tex_pdf(&tex_path, &pdf_dir);
        let _ = app.emit(
            "tex-compile-done",
            serde_json::json!({
                "tex_path": path_for_emit,
                "ok": report.ok,
                "message": report.message,
                "pdf_path": report.pdf_path,
            }),
        );
    });
    Ok(path)
}

/// v0.31.3 导出页编辑源码后保存：覆盖写回 .tex（「保存」「另存为」共用）。
#[tauri::command]
pub fn export_tex_save(path: String, content: String) -> Result<(), String> {
    export::write_tex_source(std::path::Path::new(&path), &content).map_err(|e| e.to_string())
}

/// v0.31.2 导出页内嵌预览：PDF 逐页转 PNG（base64，按页序），最多 30 页。
#[tauri::command]
pub fn export_pdf_pages(path: String) -> Result<Vec<String>, String> {
    let p = std::path::PathBuf::from(&path);
    if p.extension().map(|x| x != "pdf").unwrap_or(true) || !p.exists() {
        return Err("PDF 文件不存在".into());
    }
    Ok(export::pdf_pages_base64(&p, 110, 30))
}

/// v0.37.0 上传模板：每套模版单独一个文件夹 templates/<名>/——main.tex 为模板正文，
/// 附属文件（.cls/.sty/.bst）按原名放在同文件夹；后台编译样张 PDF 存为文件夹内
/// sample.pdf 并生成 preview.png 卡片截图（设置页网格展示用）。
#[tauri::command]
pub fn template_upload(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    path: String,
    aux: Vec<String>,
) -> Result<TemplateInfo, String> {
    state.with_vault(|v, _| {
        let src = std::path::PathBuf::from(&path);
        if !src.exists() {
            return Err(anyhow::anyhow!("模板文件不存在"));
        }
        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("无法从路径取文件名"))?;
        let templates_root = v.templates_dir();
        std::fs::create_dir_all(&templates_root)?;
        // v0.37.0 旧版平铺存储先迁走，避免与文件夹撞名
        export::migrate_templates(&templates_root);
        let tdir = export::template_dir(&templates_root, &stem);
        std::fs::create_dir_all(&tdir)?;
        std::fs::copy(&src, tdir.join("main.tex")).map_err(|e| anyhow::anyhow!("拷贝模板失败：{e}"))?;
        // 附属文件：扩展名白名单 + 仅取文件名（防路径穿越），按原名存进模板文件夹
        for a in &aux {
            let ap = std::path::PathBuf::from(a);
            let ext_ok = ap.extension()
                .map(|x| export::TEMPLATE_AUX_EXT.iter().any(|e| x == *e))
                .unwrap_or(false);
            if !ext_ok {
                return Err(anyhow::anyhow!(
                    "附属文件仅支持 {}：{}",
                    export::TEMPLATE_AUX_EXT.join("/"),
                    ap.display()
                ));
            }
            let fname = ap.file_name().map(|s| s.to_string_lossy().to_string())
                .ok_or_else(|| anyhow::anyhow!("附属文件路径无效：{}", ap.display()))?;
            std::fs::copy(&ap, tdir.join(&fname))
                .map_err(|e| anyhow::anyhow!("拷贝附属文件 {fname} 失败:{e}"))?;
        }
        // 后台编译样张（tectonic 尽力，结果经 template-ready 事件推送）：
        // 在临时目录把 main.tex + 附属文件放一起编译，产物搬进文件夹存为 sample.pdf，
        // 再生成 preview.png。
        let aux_names: Vec<String> = export::template_aux_list_dir(&tdir)
            .into_iter().map(|(_, o)| o).collect();
        let stem2 = stem.clone();
        std::thread::spawn(move || {
            let tmp = std::env::temp_dir()
                .join(format!("qv-tpl-{}-{}-{:?}", stem2, std::process::id(), std::time::SystemTime::now()));
            let report: Result<export::CompileReport, anyhow::Error> = (|| {
                std::fs::create_dir_all(&tmp)?;
                let tmp_tex = tmp.join("main.tex");
                // v0.36.1 样张编译前把通配符填成假数据（__TITLE__ 含下划线，不填编不过）
                let raw = std::fs::read_to_string(tdir.join("main.tex"))?;
                std::fs::write(&tmp_tex, export::template_sample_fill(&raw))?;
                export::stage_template_aux(&tdir, &tmp)?;
                let r = export::compile_template_pdf(&tmp_tex, &tmp);
                // 样张 PDF 落进模板文件夹（卡片预览与「样张」查看用）
                if r.ok {
                    let _ = std::fs::rename(tmp.join("main.pdf"), tdir.join("sample.pdf"));
                }
                Ok(r)
            })();
            let report = match report {
                Ok(r) => r,
                Err(e) => export::CompileReport {
                    ok: false,
                    message: format!("样张编译准备失败:{e}"),
                    pdf_path: None,
                    log: format!("样张编译准备失败:{e}"),
                },
            };
            let _ = std::fs::remove_dir_all(&tmp);

            // 每次样张编译都保留完整日志；失败事件把文件路径带给设置页。
            // 超时进程也会带回来中止前的下载日志，便于区分网络、字体和 TeX 语法问题。
            let mut message = report.message.clone();
            let log_path = match export::write_template_compile_log(&tdir, &stem2, &report) {
                Ok(path) if !report.ok => Some(path.to_string_lossy().to_string()),
                Ok(_) => None,
                Err(e) => {
                    message.push_str(&format!("；日志写入失败：{e}"));
                    None
                }
            };

            // v0.38.7 缩略图失败不静默：样张编译成功但 preview.png 没出来（多为缺 pdftoppm）
            // 时，事件里带 preview=false，前端据此提示
            let preview_ok = report.ok && export::template_preview_png(&tdir);
            let _ = app.emit(
                "template-ready",
                serde_json::json!({ "name": stem2, "ok": report.ok, "message": message, "preview": preview_ok, "log_path": log_path }),
            );
        });
        Ok(TemplateInfo {
            name: stem,
            has_pdf: false,
            has_preview: false,
            aux: aux_names,
        })
    })
}

/// 删除模板（v0.37.0 整个文件夹一起删；顺带清理旧版平铺残留文件）。
#[tauri::command]
pub fn template_delete(state: State<'_, AppState>, name: String) -> Result<(), String> {
    state.with_vault(|v, _| {
        let dir = v.templates_dir();
        // 只保留安全字符（去掉路径分隔符与点号，防目录穿越）
        let safe: String = name
            .chars()
            .filter(|c| *c != '/' && *c != '\\' && *c != '.')
            .collect();
        let _ = std::fs::remove_dir_all(dir.join(&safe));
        // 旧版平铺残留（迁移失败/旧数据）兜底清理
        let _ = std::fs::remove_file(dir.join(format!("{safe}.tex")));
        let _ = std::fs::remove_file(dir.join(format!("{safe}.pdf")));
        let _ = std::fs::remove_file(dir.join(format!("{safe}.png")));
        for (stored, _) in export::template_aux_list(&dir, &safe) {
            let _ = std::fs::remove_file(stored);
        }
        Ok(())
    })
}

/// 更新已有试卷：改名称、题目列表、每题分值与自定义输出目录，保留 created 时间（save_exam 为 UPSERT）。
/// v0.30.0：scores 与 question_ids 对齐（空串 = 未设定）；out_dir None = 清除自定义目录。
#[tauri::command(async)]
pub fn update_exam_cmd(
    state: State<'_, AppState>,
    exam_id: String,
    name: String,
    question_ids: Vec<String>,
    scores: Option<Vec<String>>,
    out_dir: Option<String>,
    // v0.30.2 本卷题干覆盖；None = 保持原有覆盖不动（前端 patch 名称/目录时不传）
    overrides: Option<std::collections::BTreeMap<String, String>>,
    // v0.30.4 本卷模版名；None = 保持不动；Some("") = 清除（回到跟随全局）
    template: Option<String>,
) -> Result<(), String> {
    state.with_vault(|_, db| {
        let spec = db
            .list_exams()?
            .into_iter()
            .find(|e| e.id == exam_id)
            .ok_or_else(|| anyhow::anyhow!("试卷不存在"))?;
        let template = match template.map(|s| s.trim().to_string()) {
            Some(t) if !t.is_empty() => Some(t),
            Some(_) => None, // 显式清除
            None => spec.template,
        };
        db.save_exam(&ExamSpec {
            id: spec.id.clone(),
            name,
            question_ids,
            created: spec.created.clone(),
            scores: scores.unwrap_or_default(),
            out_dir: out_dir.filter(|s| !s.trim().is_empty()),
            overrides: overrides.unwrap_or(spec.overrides),
            template,
        })
    })
}

// ---------- TikZ / 相似题 / 设置 ----------

#[tauri::command(async)]
pub fn render_tikz_cmd(
    state: State<'_, AppState>,
    source: String,
) -> Result<Option<String>, String> {
    state.with_vault(|v, _| tikz::render_tikz(&v.tikz_cache_dir(), &source))
}

/// 后台计算相似索引：独立线程 + 第二条数据库连接，全程不占用 vault 主锁，
/// 期间可正常搜索/编辑/导入；进度走 embed-progress 事件，结束走 embed-done 事件。
#[tauri::command]
pub fn embed_start_cmd(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.embed_running.swap(true, Ordering::SeqCst) {
        return Ok(()); // 已在后台计算中，忽略重复点击
    }
    let prepare = (|| -> Result<(PathBuf, LlmConfig), String> {
        let cfg = state.llm_cfg()?;
        // 只短暂持有主锁取一次索引路径，计算走独立连接
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((open.vault.index_path(), cfg))
    })();
    let (index_path, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.embed_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    spawn_embed_job(app, state.embed_running.clone(), index_path, cfg);
    Ok(())
}

/// 清空旧向量并全量重算（v0.26.4 嵌入文本清洗规则上线后用一次：
/// 旧向量是带答案/原始 LaTeX 的文本算的，与新的清洗后文本不在同一分布，直接比较会失真）。
#[tauri::command]
pub fn embed_reset_cmd(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state.embed_running.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let prepare = (|| -> Result<(PathBuf, LlmConfig), String> {
        let cfg = state.llm_cfg()?;
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((open.vault.index_path(), cfg))
    })();
    let (index_path, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.embed_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    if let Err(e) = IndexDb::open(&index_path).and_then(|db| db.clear_embeddings()) {
        state.embed_running.store(false, Ordering::SeqCst);
        return Err(format!("{e:#}"));
    }
    spawn_embed_job(app, state.embed_running.clone(), index_path, cfg);
    Ok(())
}

fn spawn_embed_job(
    app: AppHandle,
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    index_path: PathBuf,
    cfg: LlmConfig,
) {
    std::thread::spawn(move || {
        let outcome = (|| -> Result<u32, String> {
            let db = IndexDb::open(&index_path).map_err(|e| format!("{e:#}"))?;
            qembed::embed_missing(&db, &cfg, |done, total| {
                // 前端进度条：每批（32 题）推一次
                let _ = app.emit("embed-progress", json!({ "done": done, "total": total }));
            })
            .map_err(|e| format!("{e:#}"))
        })();
        match outcome {
            Ok(n) => {
                let _ = app.emit("embed-done", json!({ "ok": true, "count": n }));
            }
            Err(e) => {
                let _ = app.emit("embed-done", json!({ "ok": false, "error": e }));
            }
        }
        running.store(false, Ordering::SeqCst);
    });
}

/// 批量生成参考答案（后台）：对勾选题目中答案为空的题，用大语言模型独立求解并
/// 写回 `## 答案` 小节；已有答案的题目跳过。独立线程 + 第二条数据库连接，
/// 全程不占用 vault 主锁；进度走 answer-progress 事件，结果走 answer-done 事件。
#[tauri::command]
pub fn generate_answers_start_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<(), String> {
    if ids.is_empty() {
        return Err("请先勾选要生成答案的题目".into());
    }
    if state.ans_running.swap(true, Ordering::SeqCst) {
        return Ok(()); // 已在后台生成中，忽略重复点击
    }
    let prepare = (|| -> Result<(Vault, PathBuf, LlmConfig), String> {
        let cfg = state.llm_cfg()?;
        // 只短暂持有主锁取 vault 克隆与索引路径，写回走独立连接
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((open.vault.clone(), open.vault.index_path(), cfg))
    })();
    let (vault, index_path, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.ans_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    let running = state.ans_running.clone();
    std::thread::spawn(move || {
        let outcome = (|| -> Result<qanswers::AnswerGenReport, String> {
            let db = IndexDb::open(&index_path).map_err(|e| format!("{e:#}"))?;
            qanswers::generate_answers(&vault, &db, &cfg, &ids, |done, total, msg| {
                let _ = app.emit(
                    "answer-progress",
                    json!({ "done": done, "total": total, "message": msg }),
                );
            })
            .map_err(|e| format!("{e:#}"))
        })();
        match outcome {
            Ok(r) => {
                let _ = app.emit(
                    "answer-done",
                    json!({
                        "ok": true,
                        "generated": r.generated,
                        "skipped": r.skipped,
                        "errors": r.errors,
                    }),
                );
            }
            Err(e) => {
                let _ = app.emit("answer-done", json!({ "ok": false, "error": e }));
            }
        }
        running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

// ---------- WebDAV 同步（v0.44.0，桌面与 iPad 共用同一引擎） ----------

/// 立即同步：后台线程跑 core::sync::run_sync，进度走 sync-progress 事件，
/// 结果走 sync-done 事件。不占用 vault 主锁（同步直接读写 vault 文件夹，
/// 运行期间请避免同时编辑题目）。
#[tauri::command]
pub fn sync_start_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    full_check: Option<bool>,
    direction: Option<String>,
) -> Result<(), String> {
    if state.sync_running.swap(true, Ordering::SeqCst) {
        return Ok(()); // 已在同步中，忽略重复点击
    }
    let full_check = full_check.unwrap_or(false);
    let direction = match direction.as_deref() {
        Some("push") => qsync::SyncDirection::Push,
        Some("pull") => qsync::SyncDirection::Pull,
        _ => qsync::SyncDirection::Merge,
    };
    let prepare = (|| -> Result<(PathBuf, WebDavConfig), String> {
        let webdav = {
            state
                .settings
                .lock()
                .map_err(|e| e.to_string())?
                .webdav
                .clone()
                .filter(|w| !w.server_url.trim().is_empty())
                .ok_or("请先在设置的「同步」标签页填写 WebDAV 服务器")?
        };
        if webdav.username.trim().is_empty() || webdav.password.trim().is_empty() {
            return Err("请填写 WebDAV 用户名和密码（应用密码）".into());
        }
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((open.vault.root.clone(), webdav))
    })();
    let (root, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.sync_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    let running = state.sync_running.clone();
    let cancel = state.sync_cancel.clone();
    cancel.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        // v0.44.14：同步一开始就播报「正在连接远端」——计划构建前（连远端/读清单/
        // 限流退避）顶栏也有阶段提示，不再是一条无数字的静止进度条
        let _ = app.emit(
            "sync-progress",
            json!({ "phase": "准备", "done": 0, "total": 0, "path": "正在连接远端…" }),
        );
        // v0.44.13：最近一次进度计数（done/total）共享给限流通知——
        // 429 退避事件不再以 0/0 覆盖计数，顶栏持续显示「已完成/总数」
        let last_counts: Arc<Mutex<(usize, usize)>> = Arc::new(Mutex::new((0, 0)));
        let mut cb = |phase: &str, done: usize, total: usize, path: &str| {
            if let Ok(mut c) = last_counts.lock() {
                *c = (done, total);
            }
            let _ = app.emit(
                "sync-progress",
                json!({ "phase": phase, "done": done, "total": total, "path": path }),
            );
        };
        // v0.44.12：限流等待通知（429 退避时 UI 显示原因，而不是疑似卡死的静止计数）
        let app_notice = app.clone();
        let counts_for_notice = last_counts.clone();
        let notice: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |msg| {
            let (done, total) = counts_for_notice.lock().map(|c| *c).unwrap_or((0, 0));
            let _ = app_notice.emit(
                "sync-progress",
                json!({ "phase": "限流等待", "done": done, "total": total, "path": msg }),
            );
        });
        // 题库同步只处理题目文件；应用设置由设置页的「拉取/上传」按钮显式同步，
        // 不再随题库同步自动改动 settings.json。
        // 手动同步不设补传上限；max_heal 只约束下面的每日自动校验
        let mut outcome = qsync::run_sync(
            &root,
            &cfg,
            full_check,
            direction,
            &cancel,
            &mut cb,
            Some(notice.clone()),
            None,
        )
        .map_err(|e| format!("{e:#}"));
        let mut auto_check = false;
        // v0.44.10 自动收敛：零传输的快速完成（依赖 manifest/信任，对远端外力改动全盲）
        // 后，每天最多一次后台全量校验（真实列举远端、禁用信任）——远端被删/被改
        // 的文件由此自动进入传输计划。进度事件无缝衔接，顶栏继续转。
        let should_auto_check = match &outcome {
            Ok(r) => {
                r.uploaded == 0
                    && r.downloaded == 0
                    && r.conflicts.is_empty()
                    && r.errors.is_empty()
                    && !full_check
                    && direction == qsync::SyncDirection::Merge
                    && qsync::should_auto_full_check(&root)
            }
            Err(_) => false,
        };
        if should_auto_check {
            let _ = app.emit(
                "sync-progress",
                json!({ "phase": "自动校验远端", "done": 0, "total": 0, "path": "（每日自检，全量列举，请稍候）" }),
            );
            // v0.44.17：每日自动校验的补传上限 100——「标记已传却远端缺失」的
            // 病理场景（历史配置错误期上传等）不再静默重传上千个，超限报告由用户手动继续
            match qsync::run_sync(
                &root,
                &cfg,
                true,
                qsync::SyncDirection::Merge,
                &cancel,
                &mut cb,
                Some(notice),
                Some(100),
            ) {
                Ok(r2) => {
                    outcome = Ok(r2);
                    auto_check = true;
                }
                Err(e2) => {
                    outcome = Err(format!("{e2:#}"));
                    auto_check = true;
                }
            }
        }
        // v0.47.3：同步会直接改 questions/，但旧实现只刷新云端状态，不重扫索引。
        // iPad 首次打开时先扫描本地已有的部分题目，随后 WebDAV 下载其余题目，
        // 助手 vault_overview 因读取旧 SQLite 索引而少报题数。成功、失败和取消
        // 都统一增量扫描：取消/网络错误前已落盘的下载文件也必须进入索引。
        let index_error = refresh_index_after_sync(&root);
        match outcome {
            Ok(r) => {
                let _ = app.emit(
                    "sync-done",
                    json!({
                        "ok": true,
                        "auto_check": auto_check,
                        "uploaded": r.uploaded,
                        "downloaded": r.downloaded,
                        "unchanged": r.unchanged,
                        "deleted_remote": r.deleted_remote,
                        "deleted_local": r.deleted_local,
                        "conflicts": r.conflicts,
                        "errors": r.errors,
                        "trusted_reuploaded": r.trusted_reuploaded,
                        "heal_capped": r.heal_capped,
                        "heal_remaining": r.heal_remaining,
                        "index_error": index_error,
                    }),
                );
            }
            Err(e) => {
                let cancelled = e.contains("已取消");
                let _ = app.emit(
                    "sync-done",
                    json!({
                        "ok": false,
                        "cancelled": cancelled,
                        "auto_check": auto_check,
                        "error": e,
                        "index_error": index_error,
                    }),
                );
            }
        }
        running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// 同步可能只完成了部分下载就取消/失败，因此无论传输结果如何都做一次增量扫描。
/// 返回可展示给前端的索引错误；None 表示索引已与磁盘题目文件对齐。
fn refresh_index_after_sync(root: &Path) -> Option<String> {
    match Vault::open(root).and_then(|v| v.scan()) {
        Ok(_) => None,
        Err(e) => Some(format!("同步后刷新题库索引失败：{e:#}")),
    }
}

#[cfg(test)]
mod sync_index_tests {
    use super::*;

    #[test]
    fn sync_rescan_picks_up_questions_downloaded_after_initial_index() {
        let root = std::env::temp_dir().join(format!("qv-sync-index-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let v = Vault::create(&root).unwrap();
        let write_question = |id: &str| {
            let dir = v.questions_dir().join("第一章").join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("question.md"),
                format!("---\nid: {id}\ntype: 计算题\nchapter: 第一章\n---\n\n题目 {id}"),
            )
            .unwrap();
        };

        // 首次打开 iPad 时本地只有第一部分题，索引先固定在这个旧数量。
        write_question("q_old");
        assert_eq!(v.scan().unwrap().question_count, 1);
        // 模拟 WebDAV 随后直接写入的新题：不重扫时，助手读到的是旧索引。
        write_question("q_downloaded");
        assert_eq!(v.stats().unwrap().question_count, 1);

        assert_eq!(refresh_index_after_sync(&root), None);
        assert_eq!(v.stats().unwrap().question_count, 2);
        assert!(v
            .open_index()
            .unwrap()
            .get_question("q_downloaded")
            .unwrap()
            .is_some());
        let _ = fs::remove_dir_all(&root);
    }
}

#[tauri::command]
pub fn sync_cancel_cmd(state: State<'_, AppState>) {
    state.sync_cancel.store(true, Ordering::SeqCst);
}

/// 测试 WebDAV 连接（不保存配置、不改远端数据），返回 ok + 中文诊断信息。
#[tauri::command]
pub async fn sync_test_cmd(cfg: WebDavConfig) -> Result<qsync::DavTestResult, String> {
    tauri::async_runtime::spawn_blocking(move || Ok(qsync::test_connection(&cfg)))
        .await
        .map_err(|e| format!("测试连接任务失败：{e}"))?
}

/// 轻量检查当前题库与远端的同步状态（打开题库时调用；1 次 GET 清单 + 本地遍历）。
#[tauri::command]
pub async fn sync_status_cmd(
    state: State<'_, AppState>,
) -> Result<qsync::SyncStatusResult, String> {
    let (root, cfg) = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        let cfg = settings.webdav.clone().unwrap_or(WebDavConfig {
            server_url: String::new(),
            username: String::new(),
            password: String::new(),
            remote_dir: String::new(),
            sync_git_dir: None,
        });
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        (open.vault.root.clone(), cfg)
    };
    tauri::async_runtime::spawn_blocking(move || qsync::sync_status(&root, &cfg))
        .await
        .map_err(|e| format!("同步状态检查任务失败：{e}"))
}

/// 镜像同步（以本地为准 / 以远端为准）执行前预览：返回传输与删除数量，
/// 供设置页确认框显示「将删除 N 个文件」及 50% 防误删阈值是否触发。
#[tauri::command]
pub async fn sync_preview_cmd(
    state: State<'_, AppState>,
    direction: String,
) -> Result<qsync::MirrorPreview, String> {
    let dir = match direction.as_str() {
        "push" => qsync::SyncDirection::Push,
        "pull" => qsync::SyncDirection::Pull,
        _ => return Err("预览仅适用于镜像方向（push/pull）".into()),
    };
    let (root, cfg) = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        let cfg = require_webdav(settings.webdav.clone())?;
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        (open.vault.root.clone(), cfg)
    };
    tauri::async_runtime::spawn_blocking(move || qsync::mirror_preview(&root, &cfg, dir))
        .await
        .map_err(|e| format!("镜像预览任务失败：{e}"))?
        .map_err(|e| format!("{e:#}"))
}

/// 应用设置同步的结果：返回合并/上传后的完整设置，供设置页立即刷新表单。
#[derive(serde::Serialize)]
pub struct AppSettingsSyncOutcome {
    pub settings: AppSettings,
    pub action: String,
    pub remote_path: String,
    pub updated_at: i64,
    pub emb_reset: bool,
}

fn require_webdav(cfg: Option<WebDavConfig>) -> Result<WebDavConfig, String> {
    let cfg = cfg
        .filter(|w| !w.server_url.trim().is_empty())
        .ok_or("请先在设置的「同步」标签页填写 WebDAV 服务器")?;
    if cfg.username.trim().is_empty() || cfg.password.trim().is_empty() {
        return Err("请填写 WebDAV 用户名和密码（应用密码）".into());
    }
    Ok(cfg)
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
fn clear_embeddings_if_needed(state: &AppState, old: &AppSettings, new: &AppSettings) -> bool {
    if embed_cfg_key(&old.llm) == embed_cfg_key(&new.llm) {
        return false;
    }
    if let Ok(guard) = state.current.lock() {
        if let Some(open) = guard.as_ref() {
            let _ = IndexDb::open(&open.vault.index_path()).and_then(|db| db.clear_embeddings());
        }
    }
    true
}

/// 从 WebDAV 拉取应用设置并覆盖本机；设备专属字段（WebDAV 凭据、本地 OCR 路径等）保留。
#[tauri::command]
pub async fn app_settings_pull_cmd(
    state: State<'_, AppState>,
    cfg: WebDavConfig,
) -> Result<AppSettingsSyncOutcome, String> {
    let cfg = require_webdav(Some(cfg))?;
    let old = state.settings.lock().map_err(|e| e.to_string())?.clone();
    let mut next = old.clone();
    // 表单里刚填的 WebDAV 凭据要随本次落盘保留，不被旧配置覆盖。
    next.webdav = Some(cfg.clone());
    let (report, next) = tauri::async_runtime::spawn_blocking(move || {
        let cancel = AtomicBool::new(false);
        qsync::pull_app_settings(&cfg, &mut next, &cancel).map(|report| (report, next))
    })
    .await
    .map_err(|e| format!("拉取设置任务失败：{e}"))?
    .map_err(|e| format!("{e:#}"))?;
    let emb_reset = clear_embeddings_if_needed(&state, &old, &next);
    *state.settings.lock().map_err(|e| e.to_string())? = next.clone();
    Ok(AppSettingsSyncOutcome {
        settings: next,
        action: report.action,
        remote_path: report.remote_path,
        updated_at: report.remote_updated_at,
        emb_reset,
    })
}

/// 把当前设置（设置页表单值）保存到本机并上传覆盖 WebDAV 远端文件。
#[tauri::command]
pub async fn app_settings_push_cmd(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettingsSyncOutcome, String> {
    let cfg = require_webdav(settings.webdav.clone())?;
    let old = state.settings.lock().map_err(|e| e.to_string())?.clone();
    vault::save_settings(&settings).map_err(|e| format!("{e:#}"))?;
    let emb_reset = clear_embeddings_if_needed(&state, &old, &settings);
    *state.settings.lock().map_err(|e| e.to_string())? = settings.clone();
    let remote_settings = settings.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        qsync::push_app_settings(&cfg, &remote_settings, &AtomicBool::new(false))
    })
    .await
    .map_err(|e| format!("上传设置任务失败：{e}"))?
    .map_err(|e| format!("{e:#}"))?;
    Ok(AppSettingsSyncOutcome {
        settings,
        action: report.action,
        remote_path: report.remote_path,
        updated_at: report.remote_updated_at,
        emb_reset,
    })
}

// ---------- 智能助手（v0.32.0 一期：只读 agent 循环） ----------

/// 发送一条用户消息：后台线程跑 agent 循环（流式 LLM + 只读工具），
/// 增量/工具/完成/错误经 `assistant-event` 事件推送。
#[tauri::command]
pub fn assistant_send_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
    selected: Vec<String>,
    inbox_selected: Vec<String>,
) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("消息不能为空".into());
    }
    if state.assistant_running.swap(true, Ordering::SeqCst) {
        return Err("助手正在回复中，请先停止或等待本轮完成".into());
    }
    let prepare = (|| -> Result<(LlmConfig, String, Vault, PathBuf), String> {
        let (cfg, model) = state.assistant_cfg()?;
        // 只短暂持有主锁取 vault 克隆与索引路径；agent 循环里开独立索引连接
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((cfg, model, open.vault.clone(), open.vault.index_path()))
    })();
    let (cfg, model, vault, index_path) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.assistant_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    // v0.39.2 界面选中快照：发送那一刻前端传来的勾选 id，查索引拼成
    // 【界面选中】上下文块，拼在 user 消息开头（空选中不拼，普通消息不受影响）。
    // v0.41.2：待入库选中同理拼【待入库选中】块（题干从 inbox 目录读，不依赖索引）。
    // 独立索引连接、不进主锁；拼块失败不阻塞发送（退回纯文本）。
    let text = if selected.is_empty() && inbox_selected.is_empty() {
        text
    } else {
        let mut ctx = String::new();
        if !inbox_selected.is_empty() {
            match quizvault_core::agent::build_inbox_selection_context(&inbox_selected, &vault) {
                Ok(c) if !c.is_empty() => ctx.push_str(&c),
                _ => {}
            }
        }
        if !selected.is_empty() {
            match IndexDb::open(&index_path) {
                Ok(db) => match quizvault_core::agent::build_selection_context(&selected, &db) {
                    Ok(c) if !c.is_empty() => {
                        if !ctx.is_empty() {
                            ctx.push('\n');
                        }
                        ctx.push_str(&c);
                    }
                    _ => {}
                },
                Err(_) => {}
            }
        }
        if ctx.is_empty() {
            text
        } else {
            format!("{ctx}\n{text}")
        }
    };
    state.assistant_cancel.store(false, Ordering::SeqCst);
    let running = state.assistant_running.clone();
    let cancel = state.assistant_cancel.clone();
    let session = state.assistant_session.clone();
    let approval = state.assistant_approval.clone();
    let (write_mode, git_auto, python_enabled) = state.assistant_write_cfg();
    std::thread::spawn(move || {
        let outcome = (|| -> Result<quizvault_core::agent::TurnOutcome, String> {
            let client = quizvault_core::llm::LlmClient::new(cfg).map_err(|e| format!("{e:#}"))?;
            let mut session = session.lock().map_err(|e| e.to_string())?;
            // v0.34.0 权限门钩子：审批/ git 询问均为「发事件 + 阻塞等前端答复」
            let hooks = quizvault_core::agent::AgentHooks {
                mode: write_mode,
                approve: &|req| {
                    let (tx, rx) = std::sync::mpsc::channel::<bool>();
                    {
                        let mut slot = approval.lock().unwrap_or_else(|e| e.into_inner());
                        *slot = Some((req.id, tx));
                    }
                    let mut e = quizvault_core::agent::AgentEvent {
                        kind: "approval".into(),
                        text: None,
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
                    let _ = app.emit("assistant-event", e);
                    // 阻塞等待用户答复；期间可被「停止」打断（取消信号 → 视为拒绝）
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_millis(150)) {
                            Ok(allow) => return allow,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                if cancel.load(Ordering::SeqCst) {
                                    return false;
                                }
                            }
                            Err(_) => return false, // 发送端被丢弃（极端情况）→ 拒绝
                        }
                    }
                },
                ask_git_commit: &|ask| {
                    let mut e = quizvault_core::agent::AgentEvent {
                        kind: "git-ask".into(),
                        text: None,
                        tool: None,
                        tool_args: None,
                        error: None,
                        // v0.35.3：git-ask 的固定哨兵 id（=0）。不能用 u64::MAX——
                        // JS 的 Number 无法精确表示 2^64-1，JSON.parse 会四舍五入，
                        // 前端回传就对不上槽位；也不能是 None——前端 ?? -1 回传负数，
                        // u64 反序列化直接报错（用户实际踩到：integer -1, expected u64）。
                        approval_id: Some(0),
                        summary: Some(ask.summary.clone()),
                        affected: Some(ask.changed),
                        sample_ids: None,
                        detail: None,
                    };
                    e.text = Some(format!(
                        "本轮写操作：{}（共 {} 题）。是否记入 git 版本历史？",
                        ask.summary, ask.changed
                    ));
                    let _ = app.emit("assistant-event", e);
                    // git-ask 复用审批槽位（一轮里审批与 git 询问不会同时挂起）
                    let (tx, rx) = std::sync::mpsc::channel::<bool>();
                    {
                        let mut slot = approval.lock().unwrap_or_else(|e| e.into_inner());
                        *slot = Some((0, tx)); // git-ask 哨兵 id，与事件里的 approval_id 一致
                    }
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_millis(150)) {
                            Ok(allow) => return allow,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                if cancel.load(Ordering::SeqCst) {
                                    return false;
                                }
                            }
                            Err(_) => return false,
                        }
                    }
                },
                git_auto_commit: git_auto,
                python_enabled,
                on_vault_changed: &|| {
                    let _ = app.emit("assistant-vault-changed", json!({}));
                },
            };
            quizvault_core::agent::run_turn(
                &client,
                &model,
                &vault,
                &index_path,
                &mut session,
                &text,
                &cancel,
                &hooks,
                &|ev| {
                    let _ = app.emit("assistant-event", ev);
                },
            )
            .map_err(|e| format!("{e:#}"))
        })();
        match outcome {
            Ok(out) => {
                // 写操作 + git 提交成功 → 与「确认入库」同机制刷新版本历史界面
                if let Some(short) = out.git_short {
                    let _ = app.emit(
                        "git-commit",
                        json!({ "short": short, "message": format!("助手：{}", out.summary) }),
                    );
                }
            }
            Err(e) => {
                let _ = app.emit("assistant-event", json!({ "kind": "error", "error": e }));
            }
        }
        {
            let mut slot = approval.lock().unwrap_or_else(|e| e.into_inner());
            *slot = None;
        }
        running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// v0.34.0 答复助手的写操作审批 / git 提交询问（assistant-event kind=approval|git-ask）。
/// id 与挂起的请求一致才生效；allow=true 表示允许执行 / 同意提交。
#[tauri::command]
pub fn assistant_approve_cmd(
    state: State<'_, AppState>,
    id: u64,
    allow: bool,
) -> Result<(), String> {
    let slot = state.assistant_approval.lock().map_err(|e| e.to_string())?;
    match slot.as_ref() {
        Some((pending_id, tx)) if *pending_id == id => {
            let _ = tx.send(allow);
            Ok(())
        }
        Some((pending_id, _)) => Err(format!("该审批请求已失效（当前待答复 id={pending_id}）")),
        None => Err("当前没有待答复的助手请求".into()),
    }
}

/// 清空对话历史（保留系统提示）。
#[tauri::command]
pub fn assistant_clear_cmd(state: State<'_, AppState>) -> Result<(), String> {
    let mut session = state.assistant_session.lock().map_err(|e| e.to_string())?;
    *session = vec![quizvault_core::llm::Message::text(
        "system",
        quizvault_core::agent::SYSTEM_PROMPT,
    )];
    Ok(())
}

/// 取消本轮：agent 循环在工具轮之间检查该信号（当前 LLM 请求无法中途打断）。
#[tauri::command]
pub fn assistant_cancel_cmd(state: State<'_, AppState>) -> Result<(), String> {
    state.assistant_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

/// 编辑时：把粘贴的答案文本（LaTeX/Markdown 代码）转写为干净的 Markdown 答案。
/// 无状态命令，不读写题库；结果由前端填入 `## 答案` 小节。
#[tauri::command]
pub fn transcribe_answer_text_cmd(
    state: State<'_, AppState>,
    text: String,
) -> Result<String, String> {
    let cfg = state.llm_cfg()?;
    qanswers::transcribe_answer_text(&cfg, &text).map_err(|e| format!("{e:#}"))
}

/// 编辑时：把答案截图（data URL）转写为 Markdown 答案。无状态命令，不读写题库。
#[tauri::command]
pub fn transcribe_answer_image_cmd(
    state: State<'_, AppState>,
    image: String,
) -> Result<String, String> {
    let cfg = state.llm_cfg()?;
    qanswers::transcribe_answer_image(&cfg, &image).map_err(|e| format!("{e:#}"))
}

/// 待确认队列整批相似度检测（后台）：为每个待导入题目计算与题库现有题目的
/// 最佳相似度，期间不占用 vault 主锁；进度走 inbox-sim-progress，结果走 inbox-sim-done。
#[tauri::command]
pub fn inbox_similarity_start_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if state.inbox_sim_running.swap(true, Ordering::SeqCst) {
        return Ok(()); // 已在检测中，忽略重复点击
    }
    let prepare = (|| -> Result<(Vault, PathBuf, LlmConfig), String> {
        let cfg = state.llm_cfg()?;
        // 只短暂持有主锁取 vault 克隆与索引路径，计算走独立连接
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        let open = guard.as_ref().ok_or("尚未打开题库")?;
        Ok((open.vault.clone(), open.vault.index_path(), cfg))
    })();
    let (vault, index_path, cfg) = match prepare {
        Ok(v) => v,
        Err(e) => {
            state.inbox_sim_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    let running = state.inbox_sim_running.clone();
    std::thread::spawn(move || {
        let outcome = (|| -> Result<Vec<pipeline::InboxSimResult>, String> {
            let items = pipeline::list_inbox(&vault).map_err(|e| format!("{e:#}"))?;
            // 每题双文本（v0.41.0，与 embed_missing 一致）：etext 做 embedding，sig 给 LCS 通道
            let texts: Vec<(String, String)> = items
                .iter()
                .map(|it| {
                    let md = vault
                        .inbox_dir()
                        .join(&it.batch)
                        .join(format!("q_{}", it.question_id))
                        .join("question.md");
                    fs::read_to_string(&md)
                        .ok()
                        .and_then(|t| frontmatter::parse_question(&t).ok())
                        .map(|d| {
                            let body = pipeline::strip_leading_number(d.body.trim());
                            (qembed::clean_embed_text(body), qembed::clean_sig_text(body))
                        })
                        .unwrap_or_default()
                })
                .collect();
            let db = IndexDb::open(&index_path).map_err(|e| format!("{e:#}"))?;
            let matches = qembed::draft_best_matches(&db, &cfg, &texts, |done, total| {
                let _ = app.emit(
                    "inbox-sim-progress",
                    json!({ "done": done, "total": total }),
                );
            })
            .map_err(|e| format!("{e:#}"))?;
            let results = items
                .into_iter()
                .zip(matches)
                .map(|(it, m)| {
                    let (score, match_id, match_chapter, match_excerpt) = match m {
                        Some(dm) => {
                            let (chapter, excerpt) = db
                                .get_question(&dm.match_id)
                                .ok()
                                .flatten()
                                .map(|r| {
                                    let excerpt: String = r
                                        .doc
                                        .body
                                        .chars()
                                        .filter(|c| *c != '\n')
                                        .take(120)
                                        .collect();
                                    (r.doc.meta.chapter, Some(excerpt))
                                })
                                .unwrap_or((None, None));
                            (Some(dm.score as f64), Some(dm.match_id), chapter, excerpt)
                        }
                        None => (None, None, None, None),
                    };
                    pipeline::InboxSimResult {
                        batch: it.batch,
                        question_id: it.question_id,
                        score,
                        match_id,
                        match_chapter,
                        match_excerpt,
                    }
                })
                .collect();
            Ok(results)
        })();
        match outcome {
            Ok(results) => {
                let _ = app.emit("inbox-sim-done", json!({ "ok": true, "results": results }));
            }
            Err(e) => {
                let _ = app.emit("inbox-sim-done", json!({ "ok": false, "error": e }));
            }
        }
        running.store(false, Ordering::SeqCst);
    });
    Ok(())
}

#[tauri::command(async)]
pub fn similar_questions_cmd(
    state: State<AppState>,
    id: String,
    n: Option<u32>,
) -> Result<Vec<SimilarHit>, String> {
    let cfg = state.llm_cfg()?;
    let (vault, query, qtext) = state.with_vault(|v, db| {
        let query = db
            .get_embedding(&id, &cfg)?
            .ok_or_else(|| anyhow::anyhow!("该题尚未建立相似索引，请先计算相似索引"))?;
        let qtext = db
            .get_question(&id)?
            .map(|r| qembed::clean_sig_text(&r.doc.body))
            .unwrap_or_default();
        Ok::<_, anyhow::Error>((v.clone(), query, qtext))
    })?;
    let guard = state.current.lock().map_err(|e| e.to_string())?;
    let open = guard.as_ref().ok_or("尚未打开题库")?;
    let index = state.similarity_index(&vault, &open.db, &cfg)?;
    Ok(index
        .search(&query, &qtext, n.unwrap_or(5) as usize, Some(&id))
        .into_iter()
        .map(|(i, score)| {
            let (hit_id, vector, sig) = index.entry(i);
            let cos = qembed::cosine(&query, vector);
            SimilarHit {
                id: hit_id.to_string(),
                score,
                cosine: cos,
                relation: qembed::similarity_relation(cos, score, &qtext, sig),
            }
        })
        .collect())
}

#[tauri::command(async)]
pub fn similarity_judge_cmd(
    state: State<AppState>,
    id_a: String,
    id_b: String,
) -> Result<pipeline::SimilarityJudgeResult, String> {
    let cfg = state.llm_cfg()?;
    let (a, b) = state.with_vault(|_, db| {
        Ok::<_, anyhow::Error>((
            db.get_question(&id_a)?
                .ok_or_else(|| anyhow::anyhow!("题目不存在"))?
                .doc
                .body,
            db.get_question(&id_b)?
                .ok_or_else(|| anyhow::anyhow!("题目不存在"))?
                .doc
                .body,
        ))
    })?;
    pipeline::judge_similarity(&cfg, &a, &b).map_err(|e| format!("{e:#}"))
}

/// 待入库题 vs 题库题的 LLM 终审（对比面板手动按钮）：待入库题不在库中，
/// 直接读 inbox 的 question.md 取正文，与库题正文一起交给 judge_similarity。
#[tauri::command(async)]
pub fn inbox_similarity_judge_cmd(
    state: State<'_, AppState>,
    batch: String,
    question_id: String,
    id_b: String,
) -> Result<pipeline::SimilarityJudgeResult, String> {
    let cfg = state.llm_cfg()?;
    let (a, b) = state.with_vault(|v, db| {
        let md = v
            .inbox_dir()
            .join(&batch)
            .join(format!("q_{question_id}"))
            .join("question.md");
        let text =
            fs::read_to_string(&md).map_err(|e| anyhow::anyhow!("读取待确认题目失败：{e}"))?;
        let a = frontmatter::parse_question(&text)
            .map(|d| d.body)
            .unwrap_or(text);
        let b = db
            .get_question(&id_b)?
            .ok_or_else(|| anyhow::anyhow!("题目不存在"))?
            .doc
            .body;
        Ok::<_, anyhow::Error>((a, b))
    })?;
    pipeline::judge_similarity(&cfg, &a, &b).map_err(|e| format!("{e:#}"))
}

/// 待确认队列单题的 Top-N 相似题（对比面板用）：现场对待入库文本做 embedding，
/// 与题库全量向量比对。embedding 接口不可用时返回错误，前端降级为「仅显示本题」。
#[tauri::command(async)]
pub fn inbox_similar_list_cmd(
    state: State<'_, AppState>,
    batch: String,
    question_id: String,
    n: Option<u32>,
) -> Result<Vec<SimilarHit>, String> {
    let cfg = state.llm_cfg()?;
    state.with_vault(|v, db| {
        let md = v
            .inbox_dir()
            .join(&batch)
            .join(format!("q_{question_id}"))
            .join("question.md");
        let text =
            fs::read_to_string(&md).map_err(|e| anyhow::anyhow!("读取待确认题目失败：{e}"))?;
        let body = frontmatter::parse_question(&text)
            .map(|d| d.body)
            .unwrap_or(text);
        // 双文本（v0.41.0）：etext 给 embedding，sigtext 给 LCS 通道（与库存 sig 同源）
        let stripped = pipeline::strip_leading_number(body.trim());
        let etext: String = qembed::clean_embed_text(stripped);
        let sigtext: String = qembed::clean_sig_text(stripped);
        let client = quizvault_core::llm::LlmClient::new(cfg.clone())
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let mut vectors = client
            .embed(&[etext])
            .map_err(|e| anyhow::anyhow!("相似度计算失败（embedding 接口不可用）：{e:#}"))?;
        let Some(qv) = vectors.pop() else {
            return Ok(Vec::new());
        };
        let index = state
            .similarity_index(v, db, &cfg)
            .map_err(anyhow::Error::msg)?;
        Ok(index
            .search(&qv, &sigtext, n.unwrap_or(8) as usize, None)
            .into_iter()
            .map(|(i, score)| {
                let (hit_id, vector, sig) = index.entry(i);
                let cos = qembed::cosine(&qv, vector);
                SimilarHit {
                    id: hit_id.to_string(),
                    score,
                    cosine: cos,
                    relation: qembed::similarity_relation(cos, score, &sigtext, sig),
                }
            })
            .collect())
    })
}

// ---------- 本地 git 版本记录 ----------

#[cfg(not(target_os = "ios"))]
#[tauri::command]
pub fn git_history_cmd(
    state: State<AppState>,
    limit: Option<u32>,
) -> Result<Vec<CommitInfo>, String> {
    state.with_vault(|v, _| vgit::history(&v.root, limit.unwrap_or(200) as usize))
}

#[cfg(not(target_os = "ios"))]
#[tauri::command]
pub fn git_commit_cmd(state: State<AppState>, message: String) -> Result<Option<String>, String> {
    let msg = if message.trim().is_empty() {
        "记录当前状态".to_string()
    } else {
        message.trim().to_string()
    };
    state.with_vault(|v, _| vgit::commit_all(&v.root, &msg))
}

/// 硬恢复到指定提交：文件回到该版本，之后的提交仍在历史里可再恢复。
#[cfg(not(target_os = "ios"))]
#[tauri::command]
pub fn git_reset_cmd(state: State<AppState>, oid: String) -> Result<(), String> {
    state.with_vault(|v, _| {
        vgit::reset_to(&v.root, &oid)?;
        // 文件是真相源：恢复后重建派生索引
        v.scan()?;
        Ok(())
    })
}

/// fork：本地克隆当前题库到新目录，并注册进 vault 切换列表。
#[cfg(not(target_os = "ios"))]
#[tauri::command]
pub fn git_fork_cmd(state: State<AppState>, dest: String, name: String) -> Result<(), String> {
    let dest = PathBuf::from(&dest);
    state.with_vault(|v, _| vgit::fork(&v.root, &dest))?;
    vault::register_vault(&name, &dest).map_err(|e| format!("{e:#}"))
}

/// 合并另一个已注册的题库仓库（通常是本仓库的 fork）。
#[cfg(not(target_os = "ios"))]
#[tauri::command]
pub fn git_merge_cmd(
    state: State<AppState>,
    other_path: String,
    favor: Option<String>,
) -> Result<MergeOutcome, String> {
    let favor = match favor.as_deref() {
        Some("ours") => vgit::Favor::Ours,
        Some("theirs") => vgit::Favor::Theirs,
        _ => vgit::Favor::Auto,
    };
    state.with_vault(|v, _| {
        let outcome = vgit::merge_other(&v.root, Path::new(&other_path), favor)?;
        if outcome.merged {
            // 合并改动了文件：重建派生索引
            v.scan()?;
        }
        Ok(outcome)
    })
}

// ---------- iOS 桩：git 命令注册表与桌面一致，调用时返回友好错误 ----------
// iPad 版 v1 不做版本历史（见 core/Cargo.toml 的 git2 target 隔离）；
// 前端在第 1 期会按平台隐藏版本历史入口，桩函数只是双保险。

#[cfg(target_os = "ios")]
#[tauri::command]
pub fn git_history_cmd(
    _state: State<AppState>,
    _limit: Option<u32>,
) -> Result<Vec<CommitInfo>, String> {
    Err("iPad 版暂不支持版本历史，请在 Mac 上查看".into())
}

#[cfg(target_os = "ios")]
#[tauri::command]
pub fn git_commit_cmd(_state: State<AppState>, _message: String) -> Result<Option<String>, String> {
    Err("iPad 版暂不支持版本历史，请在 Mac 上操作".into())
}

#[cfg(target_os = "ios")]
#[tauri::command]
pub fn git_reset_cmd(_state: State<AppState>, _oid: String) -> Result<(), String> {
    Err("iPad 版暂不支持版本历史，请在 Mac 上操作".into())
}

#[cfg(target_os = "ios")]
#[tauri::command]
pub fn git_fork_cmd(_state: State<AppState>, _dest: String, _name: String) -> Result<(), String> {
    Err("iPad 版暂不支持版本历史，请在 Mac 上操作".into())
}

#[cfg(target_os = "ios")]
#[tauri::command]
pub fn git_merge_cmd(
    _state: State<AppState>,
    _other_path: String,
    _favor: Option<String>,
) -> Result<MergeOutcome, String> {
    Err("iPad 版暂不支持版本历史，请在 Mac 上操作".into())
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> AppSettings {
    state.settings.lock().map(|s| s.clone()).unwrap_or_default()
}

/// 保存设置；返回 true 表示 embedding 配置发生了变化、旧相似索引已自动清空
/// （v0.41.0：新旧向量不在同一分布，混用会让相似度悄悄失真——清空后前端提示重算）。
/// 比较的是解析后的有效三元组（embedding_base_url/api_key 留空时回落 base_url/api_key），
/// 所以改主接口地址而 embedding 未单独配置时也能正确触发失效。
#[tauri::command]
pub fn save_settings(state: State<AppState>, settings: AppSettings) -> Result<bool, String> {
    let old = state.settings.lock().map_err(|e| e.to_string())?.clone();
    let emb_changed = embed_cfg_key(&old.llm) != embed_cfg_key(&settings.llm);
    vault::save_settings(&settings).map_err(|e| format!("{e:#}"))?;
    if emb_changed {
        let guard = state.current.lock().map_err(|e| e.to_string())?;
        if let Some(open) = guard.as_ref() {
            let _ = IndexDb::open(&open.vault.index_path()).and_then(|db| db.clear_embeddings());
        }
    }
    let mut guard = state.settings.lock().map_err(|e| e.to_string())?;
    *guard = settings;
    Ok(emb_changed)
}

/// 用（未保存的）配置测试连接。
#[tauri::command(async)]
pub fn test_llm(cfg: LlmConfig) -> Result<String, String> {
    let client = quizvault_core::llm::LlmClient::new(cfg).map_err(|e| format!("{e:#}"))?;
    client.ping().map_err(|e| format!("{e:#}"))
}

// ---------- OCR 服务 ----------

#[derive(serde::Serialize, Clone)]
pub struct OcrStatus {
    pub url: Option<String>,
    pub ready: bool,
    pub pipeline: Option<String>,
    pub error: Option<String>,
}

fn status_from_url(url: Option<String>) -> OcrStatus {
    match &url {
        Some(u) => match quizvault_core::ocr_server::health(u) {
            Ok(h) => OcrStatus {
                url: Some(u.clone()),
                ready: h.ready && h.error.is_none(),
                pipeline: h.pipeline,
                error: h.error,
            },
            Err(e) => OcrStatus {
                url: Some(u.clone()),
                ready: false,
                pipeline: None,
                error: Some(e.to_string()),
            },
        },
        None => OcrStatus {
            url: None,
            ready: false,
            pipeline: None,
            error: None,
        },
    }
}

#[tauri::command]
pub fn ocr_status(state: State<AppState>) -> OcrStatus {
    let url = state
        .ocr_server
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|h| h.url.clone()));
    status_from_url(url)
}

#[tauri::command(async)]
pub fn ocr_start(state: State<'_, AppState>) -> Result<OcrStatus, String> {
    let url = state.ensure_ocr()?;
    Ok(status_from_url(Some(url)))
}

#[tauri::command]
pub fn ocr_stop(state: State<AppState>) {
    // Drop handle → 杀子进程
    if let Ok(mut guard) = state.ocr_server.lock() {
        *guard = None;
    }
}

/// 选一张图片测试 OCR 通路（返回 Markdown 转写）。
#[tauri::command(async)]
pub fn ocr_test(state: State<'_, AppState>, image_path: String) -> Result<String, String> {
    let url = state.ensure_ocr()?;
    let t =
        quizvault_core::ocr::PaddleServerTranscriber::new(&url).map_err(|e| format!("{e:#}"))?;
    t.transcribe(&PathBuf::from(&image_path))
        .map_err(|e| format!("{e:#}"))
}

// ---------- 导出中心（v0.30.6）：查看 / 打开导出产物 ----------

#[derive(serde::Serialize)]
pub struct DirEntryInfo {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// 列出目录内容（导出中心查看生成的 PDF / LaTeX 文件；跳过隐藏文件）。
#[tauri::command]
pub fn list_dir_cmd(path: String) -> Result<Vec<DirEntryInfo>, String> {
    let rd = fs::read_dir(&path).map_err(|e| format!("读取目录失败：{e}"))?;
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);
        out.push(DirEntryInfo {
            name,
            path: ent.path().to_string_lossy().to_string(),
            is_dir,
        });
    }
    out.sort_by(|a, b| (!a.is_dir).cmp(&(!b.is_dir)).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// v0.37.2 导出页「下载」按钮：把已生成的产物拷贝到用户另选的位置。
/// 扩展名白名单（pdf/tex），防误拷任意文件。
#[tauri::command]
pub fn copy_file_cmd(src: String, dest: String) -> Result<(), String> {
    let sp = Path::new(&src);
    let dp = Path::new(&dest);
    let ok = sp
        .extension()
        .map(|x| x == "pdf" || x == "tex")
        .unwrap_or(false);
    if !ok {
        return Err("只允许拷贝 .pdf / .tex 文件".to_string());
    }
    if !sp.is_file() {
        return Err(format!("源文件不存在：{src}"));
    }
    if let Some(parent) = dp.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败：{e}"))?;
    }
    std::fs::copy(sp, dp).map_err(|e| format!("拷贝失败：{e}"))?;
    Ok(())
}

/// 用系统默认应用打开文件（如 PDF 用预览打开）。
#[tauri::command]
pub fn open_path_cmd(path: String) -> Result<(), String> {
    // iOS 无「系统默认应用打开」概念：产物在应用容器 Documents 里，
    // 用户可在 Files App 中查看；这里显式报错而不是静默空转。
    #[cfg(target_os = "ios")]
    {
        let _ = path;
        return Err("iPad 版请在「文件」App 中查看导出的文件（应用容器 → Documents）".into());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("打开失败：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("打开失败：{e}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &path])
            .spawn()
            .map_err(|e| format!("打开失败：{e}"))?;
    }
    Ok(())
}

/// 在文件管理器中定位该文件（macOS Finder Reveal / Windows 选中 / Linux 打开所在目录）。
#[tauri::command]
pub fn reveal_path_cmd(path: String) -> Result<(), String> {
    // iOS 无 Finder 概念：同 open_path_cmd，指引去 Files App。
    #[cfg(target_os = "ios")]
    {
        let _ = path;
        return Err("iPad 版请在「文件」App 中查看（应用容器 → Documents）".into());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("定位失败：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = Path::new(&path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&path));
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("定位失败：{e}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()
            .map_err(|e| format!("定位失败：{e}"))?;
    }
    Ok(())
}
