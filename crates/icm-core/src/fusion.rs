//! Rank fusion for the v2 recall engine.
//!
//! Reciprocal Rank Fusion ([`rrf_fuse`]) merges several ranked id lists
//! using positions only, never raw scores: BM25 ranks and cosine
//! similarities live on unrelated scales, and blending them by weight lets
//! whichever arm happens to score higher dominate.
//!
//! Positions alone cannot tell a first hit that stands far above the rest
//! of its arm from one that leads by a hair, so the recall arms (lexical,
//! vector, temporal) go through [`fuse_arms`]: ranks, plus each hit's score
//! placed between the lowest and the highest score of its own arm. Scores
//! of two arms are still never compared with each other, and an arm that
//! had no way to rank a memory (the vector arm, for one stored without an
//! embedding) is left out of that memory's score instead of counting
//! against it.
//!
//! The backend-facing query/hit types live here too because `backend.rs`
//! in icm-store is compiled without the SQLite module (Postgres-only
//! builds), so they cannot be defined next to `SqliteStore`.

use std::collections::{HashMap, HashSet};

use crate::memory::Memory;
use crate::temporal::TimeWindow;

/// Standard RRF damping constant (Cormack et al., 2009).
pub const RRF_K: f32 = 60.0;

/// Damping constant of [`fuse_arms`]. Lower than [`RRF_K`], which was set
/// for merging many long lists: with two or three arms it left rank 1 and
/// rank 2 nearly equal (1/61 against 1/62), so two middling ranks outvoted
/// one arm's first hit.
pub const ARM_K: f32 = 10.0;

/// Part of a hit's value in an arm that comes from its rank in
/// [`fuse_arms`]; the rest comes from where its score sits among that arm's
/// candidates. 1.0 is rank fusion alone.
///
/// Measured on recorded recalls, against `RRF_K` and ranks alone (first
/// hit right / all evidence in the first ten): LoCoMo 57.3 % -> 65.8 % /
/// 83.7 % -> 85.2 %, LongMemEval-S 90.6 % -> 92.0 % / 96.0 % -> 96.8 %,
/// PersonaMem-32k all evidence in ten 64.2 % -> 72.5 %. Ranks alone with
/// `ARM_K` gave 59.4 % and 90.6 % first hit right.
pub const ARM_RANK_SHARE: f32 = 0.5;

/// One ranked list of memory ids, best first.
#[derive(Debug, Clone, Copy)]
pub struct RankedList<'a> {
    /// Label for diagnostics ("fts", "vec", "time"); not used in scoring.
    pub name: &'static str,
    pub ids: &'a [String],
    /// Multiplier on this list's contribution. Non-finite or negative
    /// weights count as 0.
    pub weight: f32,
}

/// One recall arm's ranked ids, best first, with what the arm measured.
#[derive(Debug, Clone, Copy)]
pub struct ScoredList<'a> {
    /// Label for diagnostics ("fts", "vec", "time"); not used in scoring.
    pub name: &'static str,
    pub ids: &'a [String],
    /// The arm's score of each id, in `ids` order, higher = better (BM25,
    /// cosine similarity). `None` for an arm that only orders its ids (in
    /// the time window or not): only their rank separates them.
    pub scores: Option<&'a [f32]>,
    /// Ids this arm had no way to rank, whatever the query: memories with
    /// no embedding, for the vector arm. The arm is left out of their
    /// score. Counted as absent from it instead, on a database where two
    /// memories in three had no embedding, such a memory came first for
    /// 35 % of 400 known-item queries (7 % on ranks alone), against 84 %
    /// with keywords alone and 86 % with this.
    pub cannot_rank: Option<&'a HashSet<String>>,
    /// Multiplier on this list's contribution. Non-finite or negative
    /// weights count as 0.
    pub weight: f32,
}

/// One fused result.
#[derive(Debug, Clone, PartialEq)]
pub struct FusedHit {
    pub id: String,
    /// Normalized to (0, 1]: 1.0 means first in every non-empty list.
    pub score: f32,
    /// 1-based rank in each input list, in input order; `None` = absent.
    pub ranks: Vec<Option<u32>>,
}

/// Parameters of a ranked (v2) search.
#[derive(Debug, Clone, Copy)]
pub struct RankedQuery<'a> {
    pub text: &'a str,
    pub embedding: Option<&'a [f32]>,
    /// Results returned after fusion.
    pub limit: usize,
    /// Candidates requested from each arm.
    pub depth: usize,
    /// Enables the temporal arm.
    pub window: Option<TimeWindow>,
}

/// What each arm measured for a hit, before fusion: unlike `score`, which
/// is normalized per query (the best hit sits near 1 whatever it is), these
/// say whether a hit is relevant at all (#521).
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct RawRelevance {
    /// BM25 of the lexical arm, higher = more relevant. `None` outside that
    /// arm or on a backend that does not report it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bm25: Option<f32>,
    /// Cosine similarity of the vector arm, in [-1, 1].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f32>,
}

impl RawRelevance {
    pub fn is_empty(&self) -> bool {
        self.bm25.is_none() && self.similarity.is_none()
    }
}

/// One ranked (v2) search result, with its 1-based rank in each arm.
#[derive(Debug, Clone)]
pub struct RankedHit {
    pub memory: Memory,
    pub score: f32,
    pub fts_rank: Option<u32>,
    pub vec_rank: Option<u32>,
    pub time_rank: Option<u32>,
    pub raw: RawRelevance,
}

fn effective_weight(weight: f32) -> f64 {
    if weight.is_finite() && weight > 0.0 {
        f64::from(weight)
    } else {
        0.0
    }
}

/// Fuse ranked lists by Reciprocal Rank Fusion.
///
/// Raw score of an id = sum over lists of `weight / (k + rank)`, rank
/// starting at 1. The returned score is that sum divided by the best
/// achievable one, `sum(weight / (k + 1))` over the non-empty lists: an
/// empty list (no embedder, no time window) is left out so it does not
/// squash every score. If every non-empty list has zero weight, all
/// scores are 0.
///
/// Order: score descending, then best rank across lists ascending, then
/// id ascending, so the output is fully deterministic. An id repeated
/// within a list counts at its first position; later ids keep their
/// position in the list as given. `k` non-finite or <= 0 falls back to
/// [`RRF_K`]. Never panics.
pub fn rrf_fuse(lists: &[RankedList<'_>], k: f32) -> Vec<FusedHit> {
    let k = if k.is_finite() && k > 0.0 {
        f64::from(k)
    } else {
        f64::from(RRF_K)
    };

    let votes: Vec<Votes<'_>> = lists
        .iter()
        .map(|list| {
            let weight = effective_weight(list.weight);
            Votes {
                ids: list.ids,
                cannot_rank: None,
                best: weight / (k + 1.0),
                values: (1..=list.ids.len())
                    .map(|rank| weight / (k + rank as f64))
                    .collect(),
            }
        })
        .collect();
    fuse_votes(&votes)
}

/// Fuse the recall arms on ranks and on each arm's own scores.
///
/// In one arm, a hit is worth
/// `rank_share * (k + 1) / (k + rank) + (1 - rank_share) * relative`,
/// where `relative` places its score between the arm's lowest (0) and
/// highest (1) score; an arm whose scores are all equal, or that has a
/// single hit, gives 1, as does a list without scores: only the rank
/// separates those. A missing or non-finite score counts as the lowest.
/// So an arm's first hit is worth 1, and how fast the rest falls follows
/// what the arm measured: a first hit far above its runners-up is not
/// outvoted by two middling ranks, as it is with ranks alone.
///
/// The returned score is the weighted mean of those values over the
/// non-empty lists, an id absent from a list counting 0 there, unless the
/// list names it in `cannot_rank`: that list is then left out of its mean.
/// In (0, 1], 1.0 = first in every non-empty list that could rank it.
/// Order, duplicates and weights as
/// [`rrf_fuse`]. `k` non-finite or <= 0 falls back to [`ARM_K`];
/// `rank_share` is clamped to [0, 1], non-finite falls back to
/// [`ARM_RANK_SHARE`]. Never panics.
pub fn fuse_arms(lists: &[ScoredList<'_>], k: f32, rank_share: f32) -> Vec<FusedHit> {
    let k = if k.is_finite() && k > 0.0 {
        f64::from(k)
    } else {
        f64::from(ARM_K)
    };
    let rank_share = if rank_share.is_finite() {
        f64::from(rank_share.clamp(0.0, 1.0))
    } else {
        f64::from(ARM_RANK_SHARE)
    };

    let votes: Vec<Votes<'_>> = lists
        .iter()
        .map(|list| {
            let weight = effective_weight(list.weight);
            let relative = relative_scores(list.ids.len(), list.scores);
            Votes {
                ids: list.ids,
                cannot_rank: list.cannot_rank,
                best: weight,
                values: relative
                    .into_iter()
                    .enumerate()
                    .map(|(pos, relative)| {
                        let by_rank = (k + 1.0) / (k + (pos + 1) as f64);
                        weight * (rank_share * by_rank + (1.0 - rank_share) * relative)
                    })
                    .collect(),
            }
        })
        .collect();
    fuse_votes(&votes)
}

/// Where each of a list's `len` hits sits between the list's lowest score
/// (0) and its highest (1); see [`fuse_arms`].
fn relative_scores(len: usize, scores: Option<&[f32]>) -> Vec<f64> {
    let Some(scores) = scores else {
        return vec![1.0; len];
    };
    let finite = || scores.iter().take(len).filter(|s| s.is_finite());
    let lowest = finite().copied().fold(f32::INFINITY, f32::min);
    let highest = finite().copied().fold(f32::NEG_INFINITY, f32::max);
    let spread = f64::from(highest) - f64::from(lowest);
    (0..len)
        .map(|pos| match scores.get(pos) {
            Some(score) if score.is_finite() => {
                if spread > 0.0 {
                    ((f64::from(*score) - f64::from(lowest)) / spread).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            _ => 0.0,
        })
        .collect()
}

/// One list ready to fuse: what each position adds to its id's total.
struct Votes<'a> {
    ids: &'a [String],
    /// One value per id, in order.
    values: Vec<f64>,
    /// The most this list can add to an id.
    best: f64,
    /// Ids scored without this list when absent from it.
    cannot_rank: Option<&'a HashSet<String>>,
}

/// Sum each id's values over the lists and order the ids; see [`rrf_fuse`].
fn fuse_votes(lists: &[Votes<'_>]) -> Vec<FusedHit> {
    struct Acc<'a> {
        id: &'a str,
        raw: f64,
        ranks: Vec<Option<u32>>,
    }

    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut accs: Vec<Acc<'_>> = Vec::new();
    let mut best_possible = 0.0_f64;

    for (list_idx, list) in lists.iter().enumerate() {
        if list.ids.is_empty() {
            continue;
        }
        best_possible += list.best;

        for (pos, (id, value)) in list.ids.iter().zip(&list.values).enumerate() {
            let rank = u32::try_from(pos + 1).unwrap_or(u32::MAX);
            let slot = *index.entry(id.as_str()).or_insert_with(|| {
                accs.push(Acc {
                    id: id.as_str(),
                    raw: 0.0,
                    ranks: vec![None; lists.len()],
                });
                accs.len() - 1
            });
            let acc = &mut accs[slot];
            if acc.ranks[list_idx].is_some() {
                continue; // duplicate within this list: first position wins
            }
            acc.ranks[list_idx] = Some(rank);
            acc.raw += value;
        }
    }

    let mut hits: Vec<FusedHit> = accs
        .into_iter()
        .map(|acc| {
            let left_out: f64 = lists
                .iter()
                .enumerate()
                .filter(|(list_idx, list)| {
                    !list.ids.is_empty()
                        && acc.ranks[*list_idx].is_none()
                        && list.cannot_rank.is_some_and(|ids| ids.contains(acc.id))
                })
                .map(|(_, list)| list.best)
                .sum();
            let best_possible = best_possible - left_out;
            let score = if best_possible > 0.0 {
                ((acc.raw / best_possible) as f32).min(1.0)
            } else {
                0.0
            };
            FusedHit {
                id: acc.id.to_string(),
                score,
                ranks: acc.ranks,
            }
        })
        .collect();

    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| best_rank(a).cmp(&best_rank(b)))
            .then_with(|| a.id.cmp(&b.id))
    });
    hits
}

fn best_rank(hit: &FusedHit) -> u32 {
    hit.ranks
        .iter()
        .flatten()
        .copied()
        .min()
        .unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn list<'a>(name: &'static str, ids: &'a [String]) -> RankedList<'a> {
        RankedList {
            name,
            ids,
            weight: 1.0,
        }
    }

    fn order(hits: &[FusedHit]) -> Vec<&str> {
        hits.iter().map(|h| h.id.as_str()).collect()
    }

    #[test]
    fn present_in_two_lists_beats_first_of_one() {
        let fts = ids(&["solo", "both"]);
        let vec = ids(&["other", "both"]);
        let hits = rrf_fuse(&[list("fts", &fts), list("vec", &vec)], RRF_K);

        assert_eq!(hits[0].id, "both");
        assert_eq!(hits[0].ranks, vec![Some(2), Some(2)]);
        // 2/(60+2) against 1/(60+1)
        assert!(hits[0].score > hits[1].score);
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn first_everywhere_scores_exactly_one() {
        let fts = ids(&["a", "b", "c"]);
        let vec = ids(&["a", "c", "b"]);
        let time = ids(&["a"]);
        let hits = rrf_fuse(
            &[list("fts", &fts), list("vec", &vec), list("time", &time)],
            RRF_K,
        );

        assert_eq!(hits[0].id, "a");
        assert_eq!(hits[0].score, 1.0);
        for h in &hits {
            assert!(h.score > 0.0 && h.score <= 1.0, "{h:?}");
        }
    }

    #[test]
    fn empty_list_is_left_out_of_normalization() {
        let fts = ids(&["a", "b"]);
        let none: Vec<String> = Vec::new();
        let hits = rrf_fuse(&[list("fts", &fts), list("vec", &none)], RRF_K);

        // Without the exclusion "a" would score 0.5.
        assert_eq!(hits[0].id, "a");
        assert_eq!(hits[0].score, 1.0);
        assert_eq!(hits[0].ranks, vec![Some(1), None]);
        let expected_b = (1.0_f64 / 62.0) / (1.0 / 61.0);
        assert!((f64::from(hits[1].score) - expected_b).abs() < 1e-6);
    }

    #[test]
    fn no_lists_or_all_empty_gives_nothing() {
        assert!(rrf_fuse(&[], RRF_K).is_empty());
        let none: Vec<String> = Vec::new();
        assert!(rrf_fuse(&[list("fts", &none), list("vec", &none)], RRF_K).is_empty());
    }

    #[test]
    fn ties_break_on_best_rank_then_id() {
        // "b" and "a" are symmetric (ranks 1 and 2, swapped): same score,
        // same best rank, so id decides.
        let fts = ids(&["b", "a"]);
        let vec = ids(&["a", "b"]);
        let hits = rrf_fuse(&[list("fts", &fts), list("vec", &vec)], RRF_K);
        assert_eq!(hits[0].score, hits[1].score);
        assert_eq!(order(&hits), vec!["a", "b"]);

        // Two single-list ids at the same rank: exact tie again.
        let left = ids(&["z"]);
        let right = ids(&["y"]);
        let hits = rrf_fuse(&[list("fts", &left), list("vec", &right)], RRF_K);
        assert_eq!(hits[0].score, hits[1].score);
        assert_eq!(order(&hits), vec!["y", "z"]);
    }

    #[test]
    fn equal_score_prefers_better_best_rank() {
        // k = 1: "top" scores 1/2 from one list at rank 1; "mid" scores
        // 1/4 + 1/4 from two lists at rank 3. Equal sums, "top" has the
        // better best rank and must come first despite sorting after "mid".
        let fts = ids(&["top", "x1", "mid"]);
        let vec = ids(&["x2", "x3", "mid"]);
        let hits = rrf_fuse(&[list("fts", &fts), list("vec", &vec)], 1.0);
        let top = hits.iter().position(|h| h.id == "top");
        let mid = hits.iter().position(|h| h.id == "mid");
        let (Some(top), Some(mid)) = (top, mid) else {
            panic!("both ids must be present: {hits:?}");
        };
        assert_eq!(hits[top].score, hits[mid].score);
        assert!(top < mid, "{hits:?}");
    }

    #[test]
    fn duplicate_id_counts_at_first_position() {
        let dup = ids(&["a", "b", "a", "c"]);
        let hits = rrf_fuse(&[list("fts", &dup)], RRF_K);

        assert_eq!(order(&hits), vec!["a", "b", "c"]);
        assert_eq!(hits[0].ranks, vec![Some(1)]);
        assert_eq!(hits[0].score, 1.0); // not 1/61 + 1/63
        assert_eq!(hits[2].ranks, vec![Some(4)]);
    }

    #[test]
    fn invalid_k_falls_back_to_default() {
        let fts = ids(&["a", "b", "c"]);
        let vec = ids(&["c", "a"]);
        let lists = [list("fts", &fts), list("vec", &vec)];
        let reference = rrf_fuse(&lists, RRF_K);

        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(rrf_fuse(&lists, bad), reference, "k = {bad}");
        }
        // A valid k other than the default does change the scores.
        assert_ne!(rrf_fuse(&lists, 1.0), reference);
    }

    #[test]
    fn weights_shift_the_order() {
        let fts = ids(&["lex", "sem"]);
        let vec = ids(&["sem", "lex"]);
        let weighted = |w_fts: f32, w_vec: f32| {
            rrf_fuse(
                &[
                    RankedList {
                        name: "fts",
                        ids: &fts,
                        weight: w_fts,
                    },
                    RankedList {
                        name: "vec",
                        ids: &vec,
                        weight: w_vec,
                    },
                ],
                RRF_K,
            )
        };

        assert_eq!(weighted(3.0, 1.0)[0].id, "lex");
        assert_eq!(weighted(1.0, 3.0)[0].id, "sem");

        // The heavier list's leader is no longer at 1.0: it is not first
        // everywhere.
        let hits = weighted(3.0, 1.0);
        let expected = (3.0_f64 / 61.0 + 1.0 / 62.0) / (4.0 / 61.0);
        assert!((f64::from(hits[0].score) - expected).abs() < 1e-6);
    }

    #[test]
    fn invalid_weights_count_as_zero_without_panicking() {
        let fts = ids(&["a", "b"]);
        let vec = ids(&["b", "a"]);
        for bad in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            let hits = rrf_fuse(
                &[
                    list("fts", &fts),
                    RankedList {
                        name: "vec",
                        ids: &vec,
                        weight: bad,
                    },
                ],
                RRF_K,
            );
            // Only the valid list drives the order; ranks are still reported.
            assert_eq!(order(&hits), vec!["a", "b"], "weight = {bad}");
            assert_eq!(hits[0].score, 1.0);
            assert_eq!(hits[0].ranks, vec![Some(1), Some(2)]);
            assert!(hits.iter().all(|h| h.score.is_finite()));
        }

        // Nothing carries weight: scores are 0, order falls back to rank.
        let hits = rrf_fuse(
            &[RankedList {
                name: "fts",
                ids: &fts,
                weight: 0.0,
            }],
            RRF_K,
        );
        assert_eq!(order(&hits), vec!["a", "b"]);
        assert!(hits.iter().all(|h| h.score == 0.0));
    }

    fn scored<'a>(name: &'static str, ids: &'a [String], scores: &'a [f32]) -> ScoredList<'a> {
        ScoredList {
            name,
            ids,
            scores: Some(scores),
            cannot_rank: None,
            weight: 1.0,
        }
    }

    fn unscored<'a>(name: &'static str, ids: &'a [String]) -> ScoredList<'a> {
        ScoredList {
            name,
            ids,
            scores: None,
            cannot_rank: None,
            weight: 1.0,
        }
    }

    /// The case ranks alone get wrong: the lexical arm has one hit far
    /// above the rest, the vector arm barely separates its candidates and
    /// puts two others just ahead of it.
    #[test]
    fn arms_keep_a_first_hit_that_stands_out() {
        let fts = ids(&["clear", "b", "c", "d"]);
        let fts_scores = [10.0, 4.0, 3.9, 1.0];
        let vec = ids(&["b", "c", "clear", "d"]);
        let vec_scores = [0.800, 0.795, 0.790, 0.600];

        let by_rank = rrf_fuse(&[list("fts", &fts), list("vec", &vec)], RRF_K);
        assert_eq!(by_rank[0].id, "b");

        let hits = fuse_arms(
            &[
                scored("fts", &fts, &fts_scores),
                scored("vec", &vec, &vec_scores),
            ],
            ARM_K,
            ARM_RANK_SHARE,
        );
        assert_eq!(order(&hits), vec!["clear", "b", "c", "d"]);
        assert_eq!(hits[0].ranks, vec![Some(1), Some(3)]);
    }

    /// Same ranks, but the lexical arm no longer separates its first hit:
    /// the memory both arms rank well comes first again.
    #[test]
    fn arms_follow_the_agreement_when_no_hit_stands_out() {
        let fts = ids(&["lead", "b", "c", "d"]);
        let fts_scores = [4.1, 4.0, 3.9, 1.0];
        let vec = ids(&["b", "c", "lead", "d"]);
        let vec_scores = [0.800, 0.795, 0.790, 0.600];
        let hits = fuse_arms(
            &[
                scored("fts", &fts, &fts_scores),
                scored("vec", &vec, &vec_scores),
            ],
            ARM_K,
            ARM_RANK_SHARE,
        );
        assert_eq!(hits[0].id, "b");
    }

    #[test]
    fn arms_first_everywhere_scores_exactly_one() {
        let fts = ids(&["a", "b", "c"]);
        let vec = ids(&["a", "c", "b"]);
        let time = ids(&["a"]);
        let none: Vec<String> = Vec::new();
        for share in [0.0, 0.3, ARM_RANK_SHARE, 1.0] {
            let hits = fuse_arms(
                &[
                    scored("fts", &fts, &[9.0, 5.0, 1.0]),
                    scored("vec", &vec, &[0.9, 0.8, 0.7]),
                    unscored("time", &time),
                    unscored("empty", &none),
                ],
                ARM_K,
                share,
            );
            assert_eq!(hits[0].id, "a", "share = {share}");
            assert_eq!(hits[0].score, 1.0, "share = {share}");
            assert_eq!(hits[0].ranks, vec![Some(1), Some(1), Some(1), None]);
            assert!(hits.iter().all(|h| h.score > 0.0 && h.score <= 1.0));
        }
    }

    #[test]
    fn arms_with_rank_share_one_order_as_rank_fusion() {
        let fts = ids(&["a", "b", "c", "d", "e"]);
        let vec = ids(&["d", "c", "f", "a"]);
        let time = ids(&["e", "f"]);
        // Scores that would reorder everything if they counted.
        let fts_scores = [9.0, 8.9, 8.8, 8.7, 0.1];
        let vec_scores = [0.9, 0.2, 0.2, 0.1];
        let hits = fuse_arms(
            &[
                scored("fts", &fts, &fts_scores),
                scored("vec", &vec, &vec_scores),
                unscored("time", &time),
            ],
            7.0,
            1.0,
        );
        let reference = rrf_fuse(
            &[list("fts", &fts), list("vec", &vec), list("time", &time)],
            7.0,
        );
        assert_eq!(order(&hits), order(&reference));
        for (hit, expected) in hits.iter().zip(&reference) {
            assert!((hit.score - expected.score).abs() < 1e-6);
            assert_eq!(hit.ranks, expected.ranks);
        }
    }

    #[test]
    fn arms_without_scores_count_by_rank_only() {
        let only = ids(&["a", "b", "c"]);
        let hits = fuse_arms(&[unscored("time", &only)], 1.0, 0.5);
        assert_eq!(order(&hits), vec!["a", "b", "c"]);
        // 0.5 * 2 / (1 + rank) + 0.5
        for (hit, expected) in hits.iter().zip([1.0, 0.5 * 2.0 / 3.0 + 0.5, 0.75]) {
            assert!((hit.score - expected).abs() < 1e-6, "{hit:?}");
        }
    }

    #[test]
    fn arms_with_equal_scores_fall_back_to_ranks() {
        let fts = ids(&["a", "b", "c"]);
        let hits = fuse_arms(&[scored("fts", &fts, &[2.0, 2.0, 2.0])], ARM_K, 0.0);
        // Nothing to tell them apart on score: all 1, the rank decides.
        assert!(hits.iter().all(|h| h.score == 1.0));
        assert_eq!(order(&hits), vec!["a", "b", "c"]);

        let single = ids(&["only"]);
        let hits = fuse_arms(&[scored("vec", &single, &[-0.4])], ARM_K, ARM_RANK_SHARE);
        assert_eq!(hits[0].score, 1.0);
    }

    #[test]
    fn arms_tolerate_bad_scores_and_parameters() {
        let fts = ids(&["a", "b", "c", "d"]);
        // Shorter than the ids, with a NaN and an infinity: those and the
        // missing one count as the lowest score.
        let hits = fuse_arms(
            &[scored("fts", &fts, &[f32::INFINITY, 3.0, f32::NAN])],
            ARM_K,
            0.0,
        );
        assert_eq!(hits.len(), 4);
        assert!(hits.iter().all(|h| h.score.is_finite()));
        assert_eq!(hits[0].id, "b");

        let vec = ids(&["c", "a"]);
        let lists = [
            scored("fts", &fts, &[4.0, 3.0, 2.0, 1.0]),
            scored("vec", &vec, &[0.9, 0.5]),
        ];
        let reference = fuse_arms(&lists, ARM_K, ARM_RANK_SHARE);
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(fuse_arms(&lists, bad, ARM_RANK_SHARE), reference);
        }
        assert_eq!(fuse_arms(&lists, ARM_K, f32::NAN), reference);
        assert_eq!(fuse_arms(&lists, ARM_K, 7.0), fuse_arms(&lists, ARM_K, 1.0));
        assert_eq!(
            fuse_arms(&lists, ARM_K, -7.0),
            fuse_arms(&lists, ARM_K, 0.0)
        );

        let zero = ScoredList {
            name: "vec",
            ids: &vec,
            scores: None,
            cannot_rank: None,
            weight: f32::NAN,
        };
        let hits = fuse_arms(&[lists[0], zero], ARM_K, ARM_RANK_SHARE);
        assert_eq!(order(&hits), vec!["a", "b", "c", "d"]);
        assert_eq!(hits[0].score, 1.0);
        assert!(fuse_arms(&[], ARM_K, ARM_RANK_SHARE).is_empty());
    }

    #[test]
    fn arms_count_a_duplicate_id_at_its_first_position() {
        let dup = ids(&["a", "b", "a"]);
        let hits = fuse_arms(
            &[scored("fts", &dup, &[3.0, 2.0, 1.0])],
            ARM_K,
            ARM_RANK_SHARE,
        );
        assert_eq!(order(&hits), vec!["a", "b"]);
        assert_eq!(hits[0].ranks, vec![Some(1)]);
        assert_eq!(hits[0].score, 1.0);
    }

    /// A memory stored without an embedding cannot be in the vector arm:
    /// that arm must not count against it.
    #[test]
    fn arms_leave_out_a_list_that_cannot_rank_an_id() {
        let fts = ids(&["plain", "both", "low"]);
        let fts_scores = [9.0, 3.0, 1.0];
        let vec = ids(&["both", "low"]);
        let vec_scores = [0.9, 0.5];
        let no_embedding: HashSet<String> = ["plain".to_string()].into();
        let fuse = |cannot_rank| {
            fuse_arms(
                &[
                    scored("fts", &fts, &fts_scores),
                    ScoredList {
                        cannot_rank,
                        ..scored("vec", &vec, &vec_scores)
                    },
                ],
                ARM_K,
                ARM_RANK_SHARE,
            )
        };

        // Counted as absent, "plain" is capped at half the scale.
        let counted = fuse(None);
        assert_eq!(counted[0].id, "both");
        assert_eq!(counted[1].score, 0.5);

        let hits = fuse(Some(&no_embedding));
        assert_eq!(order(&hits), vec!["plain", "both", "low"]);
        assert_eq!(hits[0].score, 1.0);
        assert_eq!(hits[0].ranks, vec![Some(1), None]);
        // The others are scored as before.
        assert_eq!(hits[1], counted[0]);
        assert_eq!(hits[2], counted[2]);

        // An id the list did rank is scored on it, whatever the set says.
        let ranked_anyway: HashSet<String> = ["both".to_string()].into();
        assert_eq!(fuse(Some(&ranked_anyway)), counted);

        // Left out of every list that has hits: no scale left, score 0.
        let only_vec = fuse_arms(
            &[ScoredList {
                cannot_rank: Some(&no_embedding),
                ..scored("vec", &vec, &vec_scores)
            }],
            ARM_K,
            ARM_RANK_SHARE,
        );
        assert_eq!(order(&only_vec), vec!["both", "low"]);
    }
}
