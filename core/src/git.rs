//! Vault 的本地 git 版本记录：跟踪题库文件的每次变更，支持历史查看、
//! 恢复到任意提交、fork 出副本仓库、合并两个共享历史的题库仓库。
//! 只使用本地对象库，不涉及网络远端。

use crate::model::{CommitInfo, MergeOutcome};
use anyhow::{Context, Result};
use git2::{FileFavor, IndexAddOption, MergeOptions, Oid, Repository, ResetType, Signature, Sort};
use std::fs;
use std::path::Path;

/// 合并冲突时的取舍策略。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Favor {
    /// 标准三方合并：改不同文件自动成功，同文件冲突则报告
    Auto,
    /// 冲突一律取当前仓库版本
    Ours,
    /// 冲突一律取对方仓库版本
    Theirs,
}

const BOT_NAME: &str = "集题";
const BOT_EMAIL: &str = "questionvault@local";

fn sig() -> Result<Signature<'static>> {
    Signature::now(BOT_NAME, BOT_EMAIL).context("创建提交签名失败")
}

/// 打开 vault 的 git 仓库（未初始化则初始化并做初始提交）。
/// `.qb/` 元数据与系统垃圾写入 .gitignore，不进版本记录。
pub fn ensure_repo(root: &Path) -> Result<Repository> {
    if let Ok(repo) = Repository::open(root) {
        return Ok(repo);
    }
    let repo = Repository::init(root).context("初始化 git 仓库失败")?;
    repo.set_head("refs/heads/main").context("设置主分支失败")?;
    let ignore = root.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, ".qb/\n.DS_Store\n").context("写入 .gitignore 失败")?;
    }
    commit_all_repo(&repo, "初始化题库版本记录")?;
    Ok(repo)
}

/// 暂存全部变更并提交；没有变更时返回 Ok(None)。成功返回提交短哈希。
pub fn commit_all(root: &Path, message: &str) -> Result<Option<String>> {
    let repo = Repository::open(root).context("题库尚未启用 git")?;
    commit_all_repo(&repo, message)
}

fn commit_all_repo(repo: &Repository, message: &str) -> Result<Option<String>> {
    let mut index = repo.index()?;
    index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
    index.write()?;
    let tree_oid = index.write_tree_to(repo)?;
    // 与 HEAD 比较：无变化则不提交（避免空提交）
    let head_tree = repo
        .head()
        .ok()
        .and_then(|h| h.peel_to_tree().ok())
        .map(|t| t.id());
    if head_tree == Some(tree_oid) {
        return Ok(None);
    }
    let tree = repo.find_tree(tree_oid)?;
    let sig = sig()?;
    let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
    let parent_refs: Vec<&git2::Commit> = parent.iter().collect();
    let oid = repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parent_refs)?;
    Ok(Some(oid.to_string()[..8].to_string()))
}

/// 提交历史（新→旧），limit 条。
pub fn history(root: &Path, limit: usize) -> Result<Vec<CommitInfo>> {
    let repo = Repository::open(root).context("题库尚未启用 git")?;
    // HEAD 可达集 = 当前历史链（回溯后只到被恢复的节点为止）
    let mut head_walk = repo.revwalk()?;
    head_walk.set_sorting(Sort::TIME)?;
    head_walk.push_head()?;
    let mut on_head: std::collections::HashSet<String> = std::collections::HashSet::new();
    for oid in head_walk {
        on_head.insert(oid?.to_string());
    }
    // reflog（HEAD 的引用日志）保留回溯前经过的所有提交：把 reflog 里的提交也推进遍历，
    // 这样回溯到旧节点后，"未来"的提交仍然可见（on_head=false，前端暗色呈现）
    let mut walk = repo.revwalk()?;
    // TOPOLOGICAL：父提交绝不排在子提交之前，避免同秒提交被任意排序顶到最前
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    walk.push_head()?;
    if let Ok(reflog) = repo.reflog("HEAD") {
        for e in reflog.iter() {
            let _ = walk.push(e.id_new());
        }
    }
    let mut out = Vec::new();
    for oid in walk.take(limit) {
        let oid = oid?;
        let key = oid.to_string();
        if out.iter().any(|c: &CommitInfo| c.oid == key) {
            continue;
        }
        let c = repo.find_commit(oid)?;
        out.push(CommitInfo {
            oid: key.clone(),
            short: key[..8].to_string(),
            message: c.summary().unwrap_or("").to_string(),
            time: c.time().seconds(),
            parents: c.parent_ids().map(|p| p.to_string()).collect(),
            on_head: on_head.contains(&key),
        });
    }
    Ok(out)
}

/// 硬恢复到指定提交：工作区与索引都回到该版本（之后的提交仍在历史里可再恢复）。
pub fn reset_to(root: &Path, oid_str: &str) -> Result<()> {
    let repo = Repository::open(root).context("题库尚未启用 git")?;
    let oid = Oid::from_str(oid_str).context("提交哈希格式不正确")?;
    let commit = repo.find_commit(oid).context("找不到该提交")?;
    repo.reset(commit.as_object(), ResetType::Hard, None)
        .context("恢复失败")?;
    Ok(())
}

/// fork：本地克隆当前仓库到 dest（共享对象存储，独立工作区与历史）。
/// dest 必须是不存在的路径或空目录。
pub fn fork(root: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        let empty = fs::read_dir(dest)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
        if !empty {
            anyhow::bail!("目标目录非空：请选择空目录或不存在的路径");
        }
    }
    let src = root.to_str().context("题库路径含非 UTF-8 字符")?;
    git2::build::RepoBuilder::new()
        .clone(src, dest)
        .context("克隆仓库失败")?;
    Ok(())
}

/// 合并另一个共享历史的题库仓库：fetch 对方的提交 → 三方合并 →
/// 干净（或按 favor 取舍）时自动生成一个双父合并提交并更新工作区；
/// 有冲突时返回冲突文件列表，不产生任何改动。
pub fn merge_other(root: &Path, other_root: &Path, favor: Favor) -> Result<MergeOutcome> {
    let repo = Repository::open(root).context("题库尚未启用 git")?;
    let other = Repository::open(other_root)
        .context("对方题库尚未启用 git：请先在对方仓库里打开一次题库")?;
    let local_commit = repo
        .head()
        .and_then(|h| h.peel_to_commit())
        .context("当前题库没有提交")?;
    let their_id = other
        .head()
        .and_then(|h| h.peel_to_commit())
        .map(|c| c.id())
        .context("对方题库没有提交")?;
    if local_commit.id() == their_id {
        return Ok(MergeOutcome {
            merged: false,
            commit: None,
            conflicts: Vec::new(),
        });
    }

    // fetch 对方全部分支到 refs/qv-merge/*（对象进本地库，才能合并）
    let other_str = other_root.to_str().context("对方路径含非 UTF-8 字符")?;
    let outcome = (|| -> Result<MergeOutcome> {
        let mut remote = repo.remote_anonymous(other_str)?;
        remote
            .fetch(&["+refs/heads/*:refs/qv-merge/*"], None, None)
            .context("拉取对方提交失败")?;
        // 优先取与对方 HEAD 相同的那个提交（对象一定已 fetch 到）
        let their_commit = repo.find_commit(their_id).context("找不到对方的提交")?;

        let mut opts = MergeOptions::new();
        match favor {
            Favor::Auto => {}
            Favor::Ours => {
                opts.file_favor(FileFavor::Ours);
            }
            Favor::Theirs => {
                opts.file_favor(FileFavor::Theirs);
            }
        }
        let mut index = repo
            .merge_commits(&local_commit, &their_commit, Some(&mut opts))
            .context("合并计算失败")?;
        if index.has_conflicts() {
            let mut conflicts = Vec::new();
            for entry in index.conflicts().context("读取冲突列表失败")? {
                let entry = entry?;
                if let Some(our) = entry.our {
                    conflicts.push(String::from_utf8_lossy(&our.path).to_string());
                }
            }
            conflicts.sort();
            conflicts.dedup();
            return Ok(MergeOutcome {
                merged: false,
                commit: None,
                conflicts,
            });
        }
        let tree_oid = index.write_tree_to(&repo).context("写入合并结果失败")?;
        let tree = repo.find_tree(tree_oid)?;
        // 先更新工作区与索引，再落合并提交
        repo.checkout_tree(
            tree.as_object(),
            Some(git2::build::CheckoutBuilder::new().force()),
        )
        .context("更新工作区失败")?;
        let sig = sig()?;
        let oid = repo
            .commit(
                Some("HEAD"),
                &sig,
                &sig,
                "合并题库仓库",
                &tree,
                &[&local_commit, &their_commit],
            )
            .context("创建合并提交失败")?;
        Ok(MergeOutcome {
            merged: true,
            commit: Some(oid.to_string()[..8].to_string()),
            conflicts: Vec::new(),
        })
    })();

    // 清理临时引用，失败不影响主结果
    let _ = (|| -> Result<()> {
        let names: Vec<String> = repo
            .references_glob("refs/qv-merge/*")?
            .filter_map(|r| r.ok())
            .filter_map(|r| r.name().map(String::from))
            .collect();
        for name in names {
            let _ = repo.find_reference(&name).and_then(|mut r| r.delete());
        }
        Ok(())
    })();
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, content: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, content).unwrap();
    }

    #[test]
    fn ensure_commit_history_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        write(&root, "questions/c/q1/question.md", "v1");
        ensure_repo(&root).unwrap();
        // 初始提交已包含 v1
        assert_eq!(
            fs::read_to_string(root.join("questions/c/q1/question.md")).unwrap(),
            "v1"
        );
        // 无变更不提交
        assert!(commit_all(&root, "空").unwrap().is_none());
        // 修改 → 提交 → 历史 2 条，新→旧
        write(&root, "questions/c/q1/question.md", "v2");
        let short = commit_all(&root, "第二次").unwrap().unwrap();
        let hist = history(&root, 10).unwrap();
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].short, short);
        assert_eq!(hist[0].message, "第二次");
        assert_eq!(hist[1].message, "初始化题库版本记录");
        assert_eq!(hist[1].parents.len(), 0);
        assert_eq!(hist[0].parents, vec![hist[1].oid.clone()]);
        // 恢复到初始提交
        reset_to(&root, &hist[1].oid).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("questions/c/q1/question.md")).unwrap(),
            "v1"
        );
        // 回溯后：HEAD 历史只到初始提交，但"未来"提交经 reflog 仍列出且 on_head=false
        let hist2 = history(&root, 10).unwrap();
        assert_eq!(hist2.len(), 2, "回溯后未来提交应仍可见");
        let head_idx = hist2
            .iter()
            .position(|c| c.message == "初始化题库版本记录")
            .unwrap();
        assert!(hist2[head_idx].on_head);
        let future_idx = hist2.iter().position(|c| c.message == "第二次").unwrap();
        assert!(
            !hist2[future_idx].on_head,
            "比 HEAD 新的提交应标记 on_head=false"
        );
        // .qb/ 被忽略：写进 .qb 的文件不产生新提交
        write(&root, ".qb/index.sqlite3", "junk");
        assert!(commit_all(&root, "不该提交").unwrap().is_none());
    }

    #[test]
    fn fork_and_merge_clean() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir_all(&a).unwrap();
        write(&a, "questions/c/q1/question.md", "base");
        ensure_repo(&a).unwrap();

        fork(&a, &b).unwrap();
        // 两边各改不同的文件 → 干净合并
        write(&a, "questions/c/q2/question.md", "from-a");
        commit_all(&a, "A 加题").unwrap();
        write(&b, "questions/c/q3/question.md", "from-b");
        commit_all(&b, "B 加题").unwrap();

        let outcome = merge_other(&a, &b, Favor::Auto).unwrap();
        assert!(outcome.merged, "不同文件应干净合并");
        assert!(outcome.commit.is_some());
        assert!(outcome.conflicts.is_empty());
        // 合并后两边的新题都在
        assert!(a.join("questions/c/q2/question.md").exists());
        assert!(a.join("questions/c/q3/question.md").exists());
        // 合并提交有两个父
        let hist = history(&a, 1).unwrap();
        assert_eq!(hist[0].parents.len(), 2);
    }

    #[test]
    fn merge_conflict_and_favor() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir_all(&a).unwrap();
        write(&a, "questions/c/q1/question.md", "base");
        ensure_repo(&a).unwrap();
        fork(&a, &b).unwrap();

        // 两边改同一文件不同内容 → 冲突
        write(&a, "questions/c/q1/question.md", "version-a");
        commit_all(&a, "A 改").unwrap();
        write(&b, "questions/c/q1/question.md", "version-b");
        commit_all(&b, "B 改").unwrap();

        let outcome = merge_other(&a, &b, Favor::Auto).unwrap();
        assert!(!outcome.merged);
        assert_eq!(
            outcome.conflicts,
            vec!["questions/c/q1/question.md".to_string()]
        );
        // 冲突时工作区不被改动
        assert_eq!(
            fs::read_to_string(a.join("questions/c/q1/question.md")).unwrap(),
            "version-a"
        );

        // 优先当前：取 A 的版本，合并成功
        let outcome = merge_other(&a, &b, Favor::Ours).unwrap();
        assert!(outcome.merged);
        assert_eq!(
            fs::read_to_string(a.join("questions/c/q1/question.md")).unwrap(),
            "version-a"
        );

        // 优先对方：回到 A 单独改之前的状态再试（重新造一个冲突场景用 Theirs）
        let a2 = tmp.path().join("a2");
        fs::create_dir_all(&a2).unwrap();
        write(&a2, "questions/c/q1/question.md", "base");
        ensure_repo(&a2).unwrap();
        let b2 = tmp.path().join("b2");
        fork(&a2, &b2).unwrap();
        write(&a2, "questions/c/q1/question.md", "version-a");
        commit_all(&a2, "A 改").unwrap();
        write(&b2, "questions/c/q1/question.md", "version-b");
        commit_all(&b2, "B 改").unwrap();
        let outcome = merge_other(&a2, &b2, Favor::Theirs).unwrap();
        assert!(outcome.merged);
        assert_eq!(
            fs::read_to_string(a2.join("questions/c/q1/question.md")).unwrap(),
            "version-b"
        );
    }

    #[test]
    fn merge_identical_is_noop() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir_all(&a).unwrap();
        write(&a, "questions/c/q1/question.md", "base");
        ensure_repo(&a).unwrap();
        fork(&a, &b).unwrap();
        let outcome = merge_other(&a, &b, Favor::Auto).unwrap();
        assert!(!outcome.merged);
        assert!(outcome.conflicts.is_empty());
    }
}
