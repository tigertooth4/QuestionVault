//! 章节目录管理：新建 / 重命名 / 合并 / 删除空目录。
//!
//! 章节的真相源是每题 frontmatter 里的 `chapter` 字段 + 磁盘上
//! `questions/<目录名>/<题目id>/` 的文件夹位置（两者都搬），
//! SQLite 索引由 `vault.scan()` 在搬移完成后重建。
//!
//! 改名规则（重命名与合并统一）：
//! - 命中 = 章节名精确等于源，或源是其一级前缀（`源/…`）；
//! - 命中章节的下级后缀保留：`A/x` 随 `A` 改名为 `B/x`；
//! - 已在目标名下的章节（等于目标或是目标的下级）不动。

use crate::frontmatter;
use crate::pipeline::normalize_chapter;
use crate::vault::Vault;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// 章节名 → 磁盘目录名（与 pipeline::accept_inbox_item 的清洗规则保持一致）。
pub fn safe_chapter_dir(chapter: &str) -> String {
    chapter
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect()
}

/// 目标与章节的层级数（"/" 分段数）。
/// 将一批题目移入既有章节（不新增章节；None 表示移出全部章节，归「未分类」）
pub fn set_questions_chapter(vault: &Vault, ids: &[String], chapter: Option<&str>) -> Result<u32> {
    if ids.is_empty() {
        return Ok(0);
    }
    // 校验目标章节必须已存在（题目或手工空目录），避免新增章节
    let chapter = match chapter {
        Some(raw) => {
            let c = validate_name(raw)?;
            let db = vault.open_index()?;
            if !db.chapter_has_questions(&c)? && db.chapter_meta_prefix_count(&c)? == 0 {
                bail!("章节「{c}」不存在：为避免新增章节，已中止");
            }
            Some(c)
        }
        None => None,
    };
    let db = vault.open_index()?;
    let rows = db.list_relpaths_by_ids(ids)?;
    if rows.is_empty() {
        bail!("找不到要移动的题目");
    }
    let moves: Vec<(String, String, Option<String>)> = rows
        .into_iter()
        .map(|(_, relpath, old)| (relpath, old.unwrap_or_default(), chapter.clone()))
        .collect();
    let n = apply_moves(vault, moves)?;
    vault.scan()?;
    Ok(n)
}

fn depth(name: &str) -> usize {
    name.split('/').count()
}

/// 构造改名映射：返回 Some(新章节名) 表示需要搬移，None 表示不动。
///
/// 规则：
/// - 已在目标名下（含目标本身）→ 不动；
/// - 最长源优先：`A/x` 同时命中 `A` 和 `A/x` 时按 `A/x` 算；
/// - 源是一级前缀时保留下级后缀（`A/x` 随 `A` 走 → `B/x`）；
/// - 精确命中的目录比目标深时，保留末级主题名（`A/x` 并入 `综合` → `综合/x`），
///   其余精确命中直接并入目标（`A` 并入 `综合` → `综合`）。
fn make_mapper<'a>(sources: &'a [String], target: &'a str) -> impl Fn(&str) -> Option<String> + 'a {
    move |ch: &str| {
        // 已在目标名下（含目标本身）→ 不动
        if ch == target || ch.starts_with(&format!("{target}/")) {
            return None;
        }
        // 最长源优先：`A/x` 同时命中 `A` 和 `A/x` 时按 `A/x` 算
        let mut best: Option<&str> = None;
        for s in sources {
            if ch == s.as_str() || ch.starts_with(&format!("{s}/")) {
                if best.map_or(true, |b| s.len() > b.len()) {
                    best = Some(s);
                }
            }
        }
        best.map(|s| {
            if ch == s {
                if depth(ch) > depth(target) {
                    // 比目标深的目录：保留末级主题名
                    let last = ch.rsplit('/').next().unwrap_or(ch);
                    format!("{target}/{last}")
                } else {
                    target.to_string()
                }
            } else {
                format!("{target}{}", &ch[s.len()..])
            }
        })
    }
}

/// 校验并规范化用户输入的目录名。
fn validate_name(raw: &str) -> Result<String> {
    let name = normalize_chapter(raw);
    if name.is_empty() {
        bail!("目录名不能为空");
    }
    if name.len() > 200 {
        bail!("目录名过长");
    }
    Ok(name)
}

/// 搬移一批题目：改写 frontmatter 的 chapter 字段 + 移动题目文件夹。
/// moves: (relpath, 旧章节, 新章节)；新章节为 None 表示未分类（落到「未分类」文件夹，frontmatter 去掉 chapter）。
/// 返回搬移的题数。
fn apply_moves(vault: &Vault, moves: Vec<(String, String, Option<String>)>) -> Result<u32> {
    let qdir = vault.questions_dir();
    let mut touched: Vec<PathBuf> = Vec::new();
    for (relpath, _old, new_ch) in &moves {
        let old_file = qdir.join(relpath);
        let old_dir = old_file
            .parent()
            .with_context(|| format!("题目路径缺少目录层级：{relpath}"))?
            .to_path_buf();
        let inner = old_dir
            .file_name()
            .with_context(|| format!("题目目录名为空：{relpath}"))?
            .to_os_string();
        let new_dir = qdir
            .join(safe_chapter_dir(new_ch.as_deref().unwrap_or("未分类")))
            .join(&inner);

        let text = fs::read_to_string(&old_file)
            .with_context(|| format!("读取题目文件失败：{relpath}"))?;
        let mut doc = frontmatter::parse_question(&text)
            .with_context(|| format!("frontmatter 解析失败：{relpath}"))?;
        doc.meta.chapter = new_ch.clone();
        let rendered = frontmatter::render_question(&doc);

        if new_dir != old_dir {
            if let Some(p) = new_dir.parent() {
                fs::create_dir_all(p)?;
            }
            if new_dir.exists() {
                // 理论上题目 id 全局唯一不会撞上；撞上说明库里有重复目录，保守报错
                bail!("目标目录已存在，为避免覆盖已中止：{}", new_dir.display());
            }
            fs::rename(&old_dir, &new_dir).with_context(|| {
                format!(
                    "移动题目目录失败：{} → {}",
                    old_dir.display(),
                    new_dir.display()
                )
            })?;
            touched.push(old_dir);
        }
        fs::write(new_dir.join(old_file.file_name().unwrap()), rendered)?;
    }
    // 清理搬空了的旧章节目录
    for d in touched {
        remove_empty_parents(&d, &qdir);
    }
    Ok(moves.len() as u32)
}

/// v0.34.0 智能助手写工具：把一批题目（按 id）移到目标章节。
/// target 为 None / "未分类" 表示未分类（落到「未分类」文件夹，frontmatter 去掉 chapter）。
/// 返回实际搬移的题数；调用方负责 git 提交与索引重建（此处已 scan）。
pub fn move_questions_to_chapter(
    vault: &Vault,
    ids: &[String],
    target: Option<String>,
) -> Result<u32> {
    let db = vault.open_index()?;
    let target = target.filter(|t| !t.is_empty() && t != "未分类");
    let mut moves = Vec::new();
    for id in ids {
        let rec = db
            .get_question(id)?
            .with_context(|| format!("题目不存在：{id}"))?;
        moves.push((
            rec.relpath,
            rec.doc.meta.chapter.clone().unwrap_or_default(),
            target.clone(),
        ));
    }
    if moves.is_empty() {
        return Ok(0);
    }
    let n = apply_moves(vault, moves)?;
    vault.scan()?;
    Ok(n)
}

/// 自底向上删除空目录，直到 questions/ 根或非空目录为止。
/// 目录已不存在（搬移失败外的情况：整目录已搬走）时继续向上清理。
fn remove_empty_parents(dir: &Path, root: &Path) {
    let mut cur = Some(dir.to_path_buf());
    while let Some(d) = cur {
        if d == *root {
            break;
        }
        match fs::remove_dir(&d) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => break, // 非空
        }
        cur = d.parent().map(|p| p.to_path_buf());
    }
}

/// 找出受影响的题目并套用映射。
fn collect_moves(
    vault: &Vault,
    sources: &[String],
    target: &str,
) -> Result<Vec<(String, String, String)>> {
    let db = vault.open_index()?;
    let rows = db.list_relpath_chapter()?;
    let map = make_mapper(sources, target);
    Ok(rows
        .into_iter()
        .filter_map(|(relpath, ch)| map(&ch).map(|new| (relpath, ch, new)))
        .collect())
}

/// 新建空目录（用于先把目录结构搭好，之后导入/确认题目时选它）。
pub fn create_chapter(vault: &Vault, name: &str) -> Result<()> {
    let name = validate_name(name)?;
    let db = vault.open_index()?;
    if db.chapter_has_questions(&name)? {
        bail!("目录「{name}」已存在（名下有题目）");
    }
    db.create_chapter_meta(&name)?;
    Ok(())
}

/// 删除手工创建的空目录（名下有题目时拒绝）。
pub fn delete_chapter(vault: &Vault, name: &str) -> Result<()> {
    let name = validate_name(name)?;
    let db = vault.open_index()?;
    if db.chapter_has_questions(&name)? {
        bail!("目录「{name}」名下还有题目，不能删除；可先合并或移走题目");
    }
    let n = db.delete_chapter_meta(&name)?;
    if n == 0 {
        bail!("目录「{name}」不存在或不是手工创建的目录");
    }
    Ok(())
}

/// 重命名目录：名下（含全部下级）题目的章节名与文件夹一并改。
/// 返回搬移的题目数。
pub fn rename_chapter(vault: &Vault, from: &str, to: &str) -> Result<u32> {
    let from = validate_name(from)?;
    let to = validate_name(to)?;
    if from == to {
        bail!("新旧目录名相同");
    }
    let db = vault.open_index()?;
    if !db.chapter_has_questions(&from)? {
        // 可能是手工空目录：只改 meta 记录
        if db.chapter_meta_prefix_count(&from)? == 0 {
            bail!("目录「{from}」不存在");
        }
        db.rename_chapter_meta(&from, &to)?;
        return Ok(0);
    }
    let moves: Vec<(String, String, Option<String>)> = collect_moves(vault, &[from.clone()], &to)?
        .into_iter()
        .map(|(r, o, n)| (r, o, Some(n)))
        .collect();
    let n = apply_moves(vault, moves)?;
    db.rename_chapter_meta(&from, &to)?;
    vault.scan()?;
    Ok(n)
}

/// 合并目录：sources 名下（含下级）的题目全部并入 target。
/// target 可以是已有目录，也可以是新名字（合并即建）。
/// 返回搬移的题目数。
pub fn merge_chapters(vault: &Vault, sources: &[String], target: &str) -> Result<u32> {
    let target = validate_name(target)?;
    let sources: Vec<String> = {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for s in sources {
            let n = validate_name(s)?;
            if n == target {
                continue; // 源即目标，跳过
            }
            if seen.insert(n.clone()) {
                out.push(n);
            }
        }
        out
    };
    if sources.is_empty() {
        bail!("没有可合并的源目录");
    }
    let moves: Vec<(String, String, Option<String>)> = collect_moves(vault, &sources, &target)?
        .into_iter()
        .map(|(r, o, n)| (r, o, Some(n)))
        .collect();
    let n = apply_moves(vault, moves)?;
    let db = vault.open_index()?;
    for s in &sources {
        db.delete_chapter_meta_prefix(s)?;
    }
    // 合并进了一个全新名字且没有题目 → 作为手工目录保留在树里
    if n == 0 && !db.chapter_has_questions(&target)? {
        db.create_chapter_meta(&target)?;
    }
    vault.scan()?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapper_exact_and_prefix() {
        let sources = vec!["A".to_string()];
        let map = make_mapper(&sources, "B");
        assert_eq!(map("A").as_deref(), Some("B"));
        assert_eq!(map("A/x").as_deref(), Some("B/x"));
        assert_eq!(map("A/x/y").as_deref(), Some("B/x/y"));
        assert_eq!(map("C"), None);
        // 已在目标名下不动
        assert_eq!(map("B"), None);
        assert_eq!(map("B/x"), None);
    }

    #[test]
    fn mapper_longest_source_wins() {
        let sources = vec!["A".to_string(), "A/x".to_string()];
        let map = make_mapper(&sources, "T");
        // 精确命中的 A/x 比目标 T 深 → 保留末级主题名 T/x
        assert_eq!(map("A/x").as_deref(), Some("T/x"));
        assert_eq!(map("A/y").as_deref(), Some("T/y"));
        assert_eq!(map("A").as_deref(), Some("T"));
    }

    #[test]
    fn mapper_merge_ignores_under_target() {
        let sources = vec!["A".to_string()];
        let map = make_mapper(&sources, "A/x");
        // 已在目标名下的不动；目标上级的题目并入目标
        assert_eq!(map("A/x"), None);
        assert_eq!(map("A/x/y"), None);
        assert_eq!(map("A").as_deref(), Some("A/x"));
        assert_eq!(map("A/z").as_deref(), Some("A/x/z"));
    }

    /// 端到端：建 vault → 写两道题 → 重命名一级目录（含下级）→ 校验文件、frontmatter、索引。
    #[test]
    fn rename_moves_files_and_index() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(tmp.path()).unwrap();
        let qdir = v.questions_dir();
        let write_q = |chapter_dir: &str, id: &str, chapter: &str| {
            let d = qdir.join(chapter_dir).join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("question.md"),
                format!("---\nid: {id}\nchapter: {chapter}\n---\n\n题干 {id}\n"),
            )
            .unwrap();
        };
        write_q("微积分", "q1", "微积分");
        write_q("微积分-极限", "q2", "微积分/极限");
        v.scan().unwrap();

        let n = rename_chapter(&v, "微积分", "高等数学").unwrap();
        assert_eq!(n, 2);

        // 文件夹已搬移
        assert!(qdir.join("高等数学/q1/question.md").is_file());
        assert!(qdir.join("高等数学-极限/q2/question.md").is_file());
        assert!(!qdir.join("微积分").exists());
        // frontmatter 已改写
        let t = fs::read_to_string(qdir.join("高等数学-极限/q2/question.md")).unwrap();
        assert!(t.contains("chapter: 高等数学/极限"), "{t}");
        // 索引已重建
        let db = v.open_index().unwrap();
        let rows = db.list_relpath_chapter().unwrap();
        let mut chs: Vec<String> = rows.into_iter().map(|(_, c)| c).collect();
        chs.sort();
        assert_eq!(
            chs,
            vec!["高等数学".to_string(), "高等数学/极限".to_string()]
        );
        // 旧章节目录已清空清理
        let mut leftovers: Vec<_> = fs::read_dir(&qdir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        leftovers.sort();
        assert_eq!(
            leftovers,
            vec!["高等数学".to_string(), "高等数学-极限".to_string()]
        );
    }

    /// 合并：两个二级目录并入一个新目录名；以及合并进已有父目录。
    #[test]
    fn merge_into_new_and_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(tmp.path()).unwrap();
        let qdir = v.questions_dir();
        let write_q = |dir: &str, id: &str, chapter: &str| {
            let d = qdir.join(dir).join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("question.md"),
                format!("---\nid: {id}\nchapter: {chapter}\n---\n\n题 {id}\n"),
            )
            .unwrap();
        };
        write_q("A-x", "q1", "A/x");
        write_q("B-y", "q2", "B/y");
        write_q("C", "q3", "C");
        v.scan().unwrap();

        // 并入全新名字（下级后缀保留）
        let n = merge_chapters(&v, &["A/x".to_string(), "B/y".to_string()], "综合").unwrap();
        assert_eq!(n, 2);
        let db = v.open_index().unwrap();
        let mut chs: Vec<String> = db
            .list_relpath_chapter()
            .unwrap()
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        chs.sort();
        assert_eq!(
            chs,
            vec!["C".to_string(), "综合/x".to_string(), "综合/y".to_string()]
        );

        // 并入已有父目录：下级主题保留（综合/x → C/x）
        let n = merge_chapters(&v, &["综合".to_string()], "C").unwrap();
        assert_eq!(n, 2);
        let db = v.open_index().unwrap();
        let mut chs: Vec<String> = db
            .list_relpath_chapter()
            .unwrap()
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        chs.sort();
        assert_eq!(
            chs,
            vec!["C".to_string(), "C/x".to_string(), "C/y".to_string()]
        );
    }

    /// 手工目录：新建出现在章节树统计里，删除受保护。
    #[test]
    fn meta_chapter_create_and_delete() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(tmp.path()).unwrap();
        create_chapter(&v, " 新目录 / 子目录 ").unwrap();
        let stats = v.stats().unwrap();
        assert!(stats.chapters.iter().any(|c| c.chapter == "新目录/子目录"));
        // 重名再建不报错（INSERT OR IGNORE），重复目录名输入也会被规范化
        create_chapter(&v, "新目录／子目录").unwrap();
        delete_chapter(&v, "新目录/子目录").unwrap();
        let stats = v.stats().unwrap();
        assert!(!stats.chapters.iter().any(|c| c.chapter == "新目录/子目录"));
        // 删除不存在的目录 → 报错
        assert!(delete_chapter(&v, "不存在").is_err());
    }

    /// 目录下有题时拒绝删除、拒绝重复创建。
    #[test]
    fn meta_chapter_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(tmp.path()).unwrap();
        let d = v.questions_dir().join("D").join("q1");
        fs::create_dir_all(&d).unwrap();
        fs::write(
            d.join("question.md"),
            "---\nid: q1\nchapter: D\n---\n\n题\n",
        )
        .unwrap();
        v.scan().unwrap();
        assert!(delete_chapter(&v, "D").is_err());
        assert!(create_chapter(&v, "D").is_err());
    }

    /// 题目移入章节：不新增章节（目标必须已存在）；可移出归未分类；文件与 frontmatter 跟随。
    #[test]
    fn set_questions_chapter_requires_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let v = Vault::create(tmp.path()).unwrap();
        let qdir = v.questions_dir();
        let write_q = |dir: &str, id: &str, chapter: &str| {
            let d = qdir.join(dir).join(id);
            fs::create_dir_all(&d).unwrap();
            fs::write(
                d.join("question.md"),
                format!("---\nid: {id}\nchapter: {chapter}\n---\n\n题干 {id}\n"),
            )
            .unwrap();
        };
        write_q("第一章", "q1", "第一章");
        write_q("第二章", "q2", "第二章");
        v.scan().unwrap();

        // 不存在的章节被拒绝（不新增章节）
        assert!(set_questions_chapter(&v, &["q1".into()], Some("不存在的章节")).is_err());
        // 不存在的题目被拒绝
        assert!(set_questions_chapter(&v, &["nope".into()], Some("第一章")).is_err());
        // 正常移入
        assert_eq!(
            set_questions_chapter(&v, &["q1".into()], Some("第二章")).unwrap(),
            1
        );
        assert!(qdir.join("第二章/q1/question.md").is_file());
        assert!(!qdir.join("第一章").exists());
        let t = fs::read_to_string(qdir.join("第二章/q1/question.md")).unwrap();
        assert!(t.contains("chapter: 第二章"), "{t}");
        // 移出（未分类）
        assert_eq!(set_questions_chapter(&v, &["q1".into()], None).unwrap(), 1);
        assert!(qdir.join("未分类/q1/question.md").is_file());
        let t = fs::read_to_string(qdir.join("未分类/q1/question.md")).unwrap();
        assert!(!t.contains("chapter:"), "{t}");
    }
}
