//! 组卷抽题（v0.31.0 起只保留组卷工作台的「范围抽题」；旧的按规则组卷 compose() 已随
//! 智能组卷弹窗一并移除）。纯函数实现（不依赖数据库），种子固定则结果固定。

use crate::model::*;
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// xorshift64* 伪随机数发生器：够用的洗牌随机性，且种子可复现。
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// Fisher-Yates 洗牌
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

/// 章节路径是否落在选中范围内（自身或任一选中路径的下级）。
fn in_scope(chapter: Option<&str>, scope: &[String]) -> bool {
    if scope.is_empty() {
        return true;
    }
    let Some(c) = chapter else { return false };
    scope
        .iter()
        .any(|s| c == s || c.starts_with(&format!("{s}/")))
}

/// 范围抽题：在 scope 圈定的范围内按过滤条件洗牌后取前 count 道。
/// 与 compose 同一套 RNG，种子可复现；候选不足时在 warnings 中说明。
pub fn draw_from_scope(
    pool: &[QuestionSummary],
    used: &HashSet<String>,
    req: &ScopeDrawRequest,
) -> ComposeResult {
    let seed = req.seed.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15)
    });
    let mut rng = Rng::new(seed);
    let exclude: HashSet<&str> = req.exclude_ids.iter().map(|s| s.as_str()).collect();

    let mut candidates: Vec<&QuestionSummary> = pool
        .iter()
        .filter(|s| {
            if exclude.contains(s.id.as_str()) {
                return false;
            }
            if req.exclude_used && used.contains(&s.id) {
                return false;
            }
            if !in_scope(s.chapter.as_deref(), &req.chapters) {
                return false;
            }
            if let Some(t) = &req.qtype {
                if s.qtype.as_deref() != Some(t.as_str()) {
                    return false;
                }
            }
            if let Some(d) = req.difficulty {
                if s.difficulty != Some(d) {
                    return false;
                }
            }
            if let Some(k) = &req.knowledge {
                if !s.knowledge.iter().any(|x| x == k) {
                    return false;
                }
            }
            true
        })
        .collect();

    rng.shuffle(&mut candidates);
    let take = (req.count as usize).min(candidates.len());
    let mut warnings = Vec::new();
    if take < req.count as usize {
        warnings.push(format!(
            "范围内实际只有 {} 道可选（要求 {} 道）",
            take, req.count
        ));
    }
    let questions: Vec<ComposedQuestion> = candidates
        .into_iter()
        .take(take)
        .map(|s| ComposedQuestion {
            summary: s.clone(),
            score: s.score,
        })
        .collect();
    let total_score: f64 = questions.iter().filter_map(|q| q.score).sum();
    ComposeResult {
        questions,
        warnings,
        total_score,
        seed,
    }
}

/// 换一题：同范围、同过滤，排除 exclude_ids（含被替换的那道），抽 1 道。
/// 无候选时返回 None。
pub fn redraw_one(
    pool: &[QuestionSummary],
    used: &HashSet<String>,
    req: &ScopeDrawRequest,
) -> Option<ComposedQuestion> {
    let mut one = req.clone();
    one.count = 1;
    draw_from_scope(pool, used, &one)
        .questions
        .into_iter()
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(
        id: &str,
        qtype: &str,
        chapter: &str,
        diff: i32,
        knowledge: &[&str],
        score: Option<f64>,
    ) -> QuestionSummary {
        QuestionSummary {
            id: id.into(),
            relpath: format!("questions/{chapter}/{id}/question.md"),
            qtype: Some(qtype.into()),
            chapter: Some(chapter.into()),
            difficulty: Some(diff),
            score,
            source: None,
            source_detail: None,
            snippet: String::new(),
            body: String::new(),
            knowledge: knowledge.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn pool() -> Vec<QuestionSummary> {
        let mut v = Vec::new();
        for i in 0..10 {
            let d = i % 5 + 1;
            v.push(summary(
                &format!("choice{i}"),
                "选择题",
                "第一章",
                d,
                &["极限"],
                Some(4.0),
            ));
        }
        for i in 0..6 {
            v.push(summary(
                &format!("blank{i}"),
                "填空题",
                "第二章",
                3,
                &["导数"],
                Some(4.0),
            ));
        }
        v
    }

    // ---------- 范围抽题（组卷工作台） ----------

    fn scope_req(chapters: &[&str], count: u32, seed: u64) -> ScopeDrawRequest {
        ScopeDrawRequest {
            chapters: chapters.iter().map(|s| s.to_string()).collect(),
            qtype: None,
            difficulty: None,
            knowledge: None,
            count,
            exclude_ids: Vec::new(),
            exclude_used: false,
            seed: Some(seed),
        }
    }

    #[test]
    fn scope_prefix_matches_descendants() {
        let mut p = pool(); // "第一章" 10 道 + "第二章" 6 道
        p.push(summary("x1", "选择题", "第一章/1.1 极限", 2, &[], None));
        p.push(summary(
            "x2",
            "选择题",
            "第一章/1.1 极限/洛必达",
            2,
            &[],
            None,
        ));
        p.push(summary("x3", "选择题", "第一章xyz", 2, &[], None)); // 不是下级，不应命中
                                                                    // 圈 "第一章"（父节点）应命中自身 + 1.1 + 1.1/洛必达 = 12 道，不含 "第一章xyz"
        let r = draw_from_scope(&p, &HashSet::new(), &scope_req(&["第一章"], 20, 5));
        assert_eq!(r.questions.len(), 12);
        assert!(!r.questions.iter().any(|q| q.summary.id == "x3"));
        assert_eq!(r.warnings.len(), 1, "要求 20 实际 12，应警告");
    }

    #[test]
    fn scope_multi_select_unions() {
        let p = pool();
        let r = draw_from_scope(
            &p,
            &HashSet::new(),
            &scope_req(&["第一章", "第二章"], 20, 5),
        );
        assert_eq!(r.questions.len(), 16); // 两章全选 = 全库
    }

    #[test]
    fn scope_draw_no_duplicates_and_respects_exclude() {
        let p = pool();
        let mut req = scope_req(&["第一章"], 10, 42);
        req.exclude_ids = vec!["choice0".into(), "choice1".into()];
        let r = draw_from_scope(&p, &HashSet::new(), &req);
        assert_eq!(r.questions.len(), 8);
        let ids: HashSet<_> = r.questions.iter().map(|q| q.summary.id.clone()).collect();
        assert_eq!(ids.len(), 8);
        assert!(!ids.contains("choice0") && !ids.contains("choice1"));
    }

    #[test]
    fn scope_same_seed_reproducible() {
        let p = pool();
        let a = draw_from_scope(&p, &HashSet::new(), &scope_req(&[], 6, 7));
        let b = draw_from_scope(&p, &HashSet::new(), &scope_req(&[], 6, 7));
        let c = draw_from_scope(&p, &HashSet::new(), &scope_req(&[], 6, 8));
        let ida: Vec<_> = a.questions.iter().map(|q| q.summary.id.clone()).collect();
        assert_eq!(
            ida,
            b.questions
                .iter()
                .map(|q| q.summary.id.clone())
                .collect::<Vec<_>>()
        );
        assert_ne!(
            ida,
            c.questions
                .iter()
                .map(|q| q.summary.id.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn redraw_one_respects_exclude_and_scope() {
        let p = pool();
        // 范围内只剩 choice5 可选
        let mut req = scope_req(&["第一章"], 1, 11);
        req.difficulty = Some(1);
        req.knowledge = Some("极限".into());
        req.exclude_ids = vec!["choice0".into()];
        let one = redraw_one(&p, &HashSet::new(), &req).expect("应有候选");
        assert_eq!(one.summary.id, "choice5");
        // 全部排除 → None（choice0 不再排除后会重新可选，需同时排除两道）
        req.exclude_ids = vec!["choice0".into(), "choice5".into()];
        assert!(redraw_one(&p, &HashSet::new(), &req).is_none());
    }
}
