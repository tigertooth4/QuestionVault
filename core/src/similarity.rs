use crate::db::IndexDb;
use crate::embed::{cosine, hybrid_score};
use crate::model::LlmConfig;
use anyhow::Result;
use instant_distance::{Builder, HnswMap, Point, Search};
use std::collections::HashMap;

const ANN_CANDIDATES: usize = 64;
const LEXICAL_CANDIDATES: usize = 32;
const EXACT_LIMIT: usize = 1000;

#[derive(Clone)]
struct Vector(Vec<f32>);

impl Point for Vector {
    fn distance(&self, other: &Self) -> f32 {
        1.0 - cosine(&self.0, &other.0)
    }
}

struct Entry {
    id: String,
    vector: Vec<f32>,
    sig: String,
}

pub struct SimilarityIndex {
    entries: Vec<Entry>,
    hnsw: Option<HnswMap<Vector, usize>>,
    postings: HashMap<String, Vec<usize>>,
}

impl SimilarityIndex {
    pub fn build(db: &IndexDb, cfg: &LlmConfig) -> Result<Self> {
        Ok(Self::from_rows(db.all_embeddings(cfg)?))
    }

    pub fn from_rows(rows: Vec<(String, Vec<f32>, String)>) -> Self {
        let mut entries = Vec::with_capacity(rows.len());
        let mut postings: HashMap<String, Vec<usize>> = HashMap::new();
        for (id, vector, sig) in rows {
            let index = entries.len();
            for token in lexical_tokens(&sig) {
                postings.entry(token).or_default().push(index);
            }
            entries.push(Entry { id, vector, sig });
        }
        let hnsw = if entries.len() > EXACT_LIMIT {
            let points: Vec<Vector> = entries.iter().map(|e| Vector(e.vector.clone())).collect();
            Some(
                Builder::default()
                    .ef_construction(200)
                    .ef_search(128)
                    .seed(42)
                    .build(points, (0..entries.len()).collect()),
            )
        } else {
            None
        };
        Self {
            entries,
            hnsw,
            postings,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry(&self, index: usize) -> (&str, &[f32], &str) {
        let entry = &self.entries[index];
        (&entry.id, &entry.vector, &entry.sig)
    }

    pub fn search(
        &self,
        vector: &[f32],
        sig: &str,
        n: usize,
        exclude: Option<&str>,
    ) -> Vec<(usize, f32)> {
        self.search_filtered(vector, sig, n, exclude, |_| true)
    }

    pub fn search_before(&self, vector: &[f32], sig: &str, before: usize) -> Vec<(usize, f32)> {
        self.search_filtered(vector, sig, 1, None, |i| i < before)
    }

    fn search_filtered(
        &self,
        vector: &[f32],
        sig: &str,
        n: usize,
        exclude: Option<&str>,
        include: impl Fn(usize) -> bool,
    ) -> Vec<(usize, f32)> {
        if self.entries.is_empty() || n == 0 {
            return Vec::new();
        }
        let mut candidates: Vec<usize> = if let Some(hnsw) = &self.hnsw {
            let mut search = Search::default();
            hnsw.search(&Vector(vector.to_vec()), &mut search)
                .take(ANN_CANDIDATES)
                .map(|item| *item.value)
                .collect()
        } else {
            (0..self.entries.len()).collect()
        };
        let allowed = |i: usize| include(i) && exclude != Some(self.entries[i].id.as_str());
        let mut seen: std::collections::HashSet<usize> = candidates.iter().copied().collect();
        let mut lexical = Vec::new();
        for token in lexical_tokens(sig) {
            if let Some(ids) = self.postings.get(&token) {
                for &id in ids {
                    if allowed(id) && seen.insert(id) {
                        lexical.push(id);
                    }
                }
            }
        }
        lexical.truncate(LEXICAL_CANDIDATES);
        candidates.extend(lexical);
        let mut scored: Vec<(usize, f32)> = candidates
            .into_iter()
            .filter(|&i| allowed(i))
            .map(|i| {
                (
                    i,
                    hybrid_score(
                        cosine(vector, &self.entries[i].vector),
                        sig,
                        &self.entries[i].sig,
                    ),
                )
            })
            .collect();
        if self.hnsw.is_some() && scored.len() < n {
            for i in 0..self.entries.len() {
                if seen.insert(i) && allowed(i) {
                    scored.push((
                        i,
                        hybrid_score(
                            cosine(vector, &self.entries[i].vector),
                            sig,
                            &self.entries[i].sig,
                        ),
                    ));
                }
            }
        }
        scored.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.entries[a.0].id.cmp(&self.entries[b.0].id))
        });
        scored.truncate(n);
        scored
    }
}

fn lexical_tokens(sig: &str) -> Vec<String> {
    let chars: Vec<char> = sig
        .chars()
        .take(2000)
        .filter(|c| c.is_alphanumeric())
        .collect();
    let mut out = Vec::new();
    if chars.len() >= 2 {
        for pair in chars.windows(2) {
            out.push(pair.iter().collect());
        }
    } else if let Some(&c) = chars.first() {
        out.push(c.to_string());
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn index(count: usize, dims: usize) -> SimilarityIndex {
        let entries = (0..count)
            .map(|i| {
                let mut vector = vec![0.0; dims];
                vector[i % dims] = 1.0;
                Entry {
                    id: format!("q{i}"),
                    vector,
                    sig: format!("题目{i}"),
                }
            })
            .collect();
        SimilarityIndex {
            entries,
            hnsw: None,
            postings: HashMap::new(),
        }
    }

    #[test]
    fn cosine_rejects_dimension_mismatch() {
        assert_eq!(cosine(&[1.0, 0.0], &[1.0]), 0.0);
    }

    #[test]
    fn exact_search_matches_brute_force() {
        let index = index(1000, 64);
        let query: Vec<f32> = (0..64).map(|i| if i == 17 { 1.0 } else { 0.0 }).collect();
        let got = index.search(&query, "题目17", 8, None);
        assert!(got.iter().any(|(i, _)| *i == 17));
        assert_eq!(got.len(), 8);
        assert!(got.windows(2).all(|w| w[0].1 >= w[1].1));
    }

    #[test]
    fn batch_search_only_considers_prior_entries() {
        let index = index(100, 8);
        let query = vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert!(index.search_before(&query, "题目0", 0).is_empty());
        let got = index.search_before(&query, "题目0", 1);
        assert_eq!(got.len(), 1);
        assert_eq!(index.entry(got[0].0).0, "q0");
    }

    #[test]
    fn batch_search_falls_back_when_ann_candidates_are_filtered_out() {
        let mut rows = Vec::with_capacity(1001);
        rows.push(("q0".to_string(), vec![0.0, 1.0], String::new()));
        rows.extend((1..1001).map(|i| (format!("q{i}"), vec![1.0, 0.0], String::new())));
        let index = SimilarityIndex::from_rows(rows);
        let got = index.search_before(&[1.0, 0.0], "", 1);
        assert_eq!(got.len(), 1);
        assert_eq!(index.entry(got[0].0).0, "q0");
    }

    #[test]
    #[ignore = "run with --release --ignored for 1k/10k ANN recall and latency"]
    fn ann_recall_and_latency() {
        for count in [1000, 10_000] {
            let dims = 128;
            let rows: Vec<(String, Vec<f32>, String)> = (0..count)
                .map(|i| {
                    let mut state = (i as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
                    let vector = (0..dims)
                        .map(|_| {
                            state ^= state << 13;
                            state ^= state >> 7;
                            state ^= state << 17;
                            ((state >> 40) as f32 / 8388608.0) - 1.0
                        })
                        .collect();
                    (format!("q{i}"), vector, format!("题目{i}"))
                })
                .collect();
            let mut hnsw = None;
            let mut postings: HashMap<String, Vec<usize>> = HashMap::new();
            let mut entries: Vec<Entry> = Vec::new();
            for (id, vector, sig) in rows {
                for token in lexical_tokens(&sig) {
                    postings.entry(token).or_default().push(entries.len());
                }
                entries.push(Entry { id, vector, sig });
            }
            if count > EXACT_LIMIT {
                hnsw = Some(
                    Builder::default()
                        .ef_construction(200)
                        .ef_search(128)
                        .seed(42)
                        .build(
                            entries.iter().map(|e| Vector(e.vector.clone())).collect(),
                            (0..count).collect(),
                        ),
                );
            }
            let index = SimilarityIndex {
                entries,
                hnsw,
                postings,
            };
            let mut recalls = Vec::new();
            let start = Instant::now();
            for q in [0, 1, 42, count / 2, count - 1] {
                let query = index.entries[q].vector.clone();
                let got = index.search(&query, &index.entries[q].sig, 8, None);
                let truth = index.entries[q].id.clone();
                recalls.push(usize::from(
                    got.iter().any(|(i, _)| index.entries[*i].id == truth),
                ));
            }
            let elapsed = start.elapsed();
            let recall = recalls.iter().filter(|&&x| x == 1).count() as f32 / recalls.len() as f32;
            println!(
                "count={count} recall@8={recall:.3} avg_query={:?}",
                elapsed / 5
            );
            assert!(recall >= 0.8);
        }
    }

    #[test]
    fn regression_intent_and_partial_overlap() {
        let a = crate::embed::clean_sig_text("求 $f(x)=x^3-3x$ 的单调区间和极值。");
        let b = crate::embed::clean_sig_text("求 $f(x)=x^3-3x$ 的拐点。");
        assert!(hybrid_score(0.95, &a, &b) < 0.98);
        let big =
            crate::embed::clean_sig_text("(1) $a_n=1/n$ 求极限；(2) 判断单调性；(3) 证明有界。");
        let small = crate::embed::clean_sig_text("(1) $a_n=1/n$ 求极限；(2) 判断单调性。");
        assert!(hybrid_score(0.99, &big, &small) < 0.98);
        assert_eq!(
            crate::embed::similarity_relation(0.1, 0.1, &big, &small),
            crate::model::SimilarityRelation::Different
        );
        assert_eq!(
            crate::embed::similarity_relation(0.1, 0.4, &big, &small),
            crate::model::SimilarityRelation::Related
        );
        let bounded = crate::embed::clean_sig_text("证明函数 $f(x)$ 在 $[a,+\\infty)$ 上有界。");
        let uniform =
            crate::embed::clean_sig_text("证明函数 $f(x)$ 在 $[a,+\\infty)$ 上一致连续。");
        assert!(hybrid_score(0.9120879, &bounded, &uniform) <= 0.72);
        assert_eq!(
            crate::embed::similarity_relation(0.99, 0.72, &bounded, &uniform),
            crate::model::SimilarityRelation::Partial
        );
        let a = crate::embed::clean_sig_text("设 $f(x)=\\dfrac{1}{x}$，求极限。");
        let b = crate::embed::clean_sig_text("设 $f(x)=\\frac{1}{x}$，求极限。");
        assert_eq!(a, b);
        assert_eq!(
            crate::embed::similarity_relation(0.99, 1.0, &a, &b),
            crate::model::SimilarityRelation::Same
        );
    }
}
