use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_memory::{MemoryRead, MemorySearch, MemoryStatus, Vault};
use aura_persistence_core::Connection;
use aura_persistence_v2::{
    memory::{MemoryIndex, RankedCandidate},
    retrieval::QueryTerms,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Copy)]
pub(super) enum Scoring {
    A0,
    R1(f64),
}

#[derive(Clone, Copy)]
pub(super) enum AliasPlacement {
    Positioned(f64),
    Scaled(f64),
}

#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) row: RankedCandidate,
    rel: f64,
    weights: Weights,
}

#[derive(Clone)]
struct Weights {
    category: String,
    importance: u8,
    confidence: f64,
    recall_weight: f64,
    confirmed: Option<UtcTimestamp>,
    update_unknown: bool,
}

impl Candidate {
    fn rescore(&mut self, scoring: Scoring, now: UtcTimestamp) {
        let weights = &self.weights;
        self.row.score = match scoring {
            Scoring::A0 => {
                let days = (now.value() - self.row.updated_at.value()).whole_days().max(0) as f64;
                self.rel
                    * f64::from(weights.importance)
                    * weights.confidence
                    * weights.recall_weight
                    / (1.0 + days / 90.0)
            }
            Scoring::R1(0.25) => self.row.score,
            Scoring::R1(mu) => self.r1_score(mu, self.freshness(now)),
        };
    }

    pub(super) fn r1_score(&self, mu: f64, freshness: f64) -> f64 {
        let weights = &self.weights;
        let priority = (f64::from(weights.importance - 1) / 4.0
            + weights.recall_weight.min(2.0) / 2.0
            + weights.confidence)
            / 3.0;
        self.rel * (1.0 + mu * priority) * freshness
    }

    pub(super) fn freshness(&self, now: UtcTimestamp) -> f64 {
        if matches!(
            self.weights.category.as_str(),
            "rules"
                | "conventions"
                | "decisions"
                | "architecture"
                | "commands"
                | "build"
                | "modules"
                | "user"
                | "environment"
        ) {
            return 1.0;
        }
        if self.weights.update_unknown {
            return 0.75;
        }
        let at = self.weights.confirmed.unwrap_or(self.row.updated_at);
        let days = (now.value() - at.value()).whole_seconds().max(0) as f64 / 86_400.0;
        2_f64.powf(-days / 90.0).max(0.5)
    }
}

pub(super) struct EvalVault<'a> {
    pub(super) vault: &'a Vault,
    pub(super) index: MemoryIndex,
    db: Connection,
}

impl<'a> EvalVault<'a> {
    pub(super) fn new(vault: &'a Vault, cache: &Path) -> Self {
        let db = Connection::open(cache).expect("fixture cache");
        let index = MemoryIndex::open_recall_reader(cache).expect("same production reader");
        Self { vault, index, db }
    }

    pub(super) fn live_paths(&self) -> Vec<String> {
        let mut paths = self
            .db
            .prepare(
                "SELECT relative_path FROM memory_entries WHERE valid=1
              AND status NOT IN ('forgotten','archived','superseded') ORDER BY relative_path",
            )
            .expect("select fixture writes");
        paths
            .query_map([], |row| row.get(0))
            .expect("fixture paths")
            .collect::<Result<_, _>>()
            .expect("valid paths")
    }

    pub(super) fn read(&self, path: &str) -> MemoryRead {
        self.vault
            .read_path(&WorkspacePath::parse(path).expect("fixture path"))
            .expect("current fixture Markdown")
    }

    pub(super) fn current(&self, path: &str, hash: &str) -> bool {
        let Ok(path) = WorkspacePath::parse(path) else { return false };
        self.vault.read_path(&path).is_ok_and(|note| {
            note.hash == hash
                && matches!(
                    note.note.metadata.status,
                    MemoryStatus::Active | MemoryStatus::Conflicted
                )
        })
    }

    pub(super) fn rank(
        &self,
        terms: &QueryTerms,
        cap: usize,
        scoring: Scoring,
        now: UtcTimestamp,
    ) -> Vec<Candidate> {
        assert!(!terms.is_empty());
        let native = self
            .index
            .ranked_candidates(&MemorySearch::default(), terms, cap)
            .expect("production candidate window");
        if native.is_empty() {
            return Vec::new();
        }
        let paths =
            serde_json::to_string(&native.iter().map(|row| row.path.as_str()).collect::<Vec<_>>())
                .expect("bounded candidate paths");
        let mut facts = self
            .db
            .prepare(
                "SELECT e.relative_path,e.category,e.importance,e.confidence,e.recall_weight,
                    e.last_confirmed_at,EXISTS(
                        SELECT 1 FROM json_each(e.unknown_fields) WHERE value='updated_at'
                    ),f.body,bm25(memory_fts)
             FROM memory_fts f JOIN memory_entries e ON e.relative_path=f.relative_path
             WHERE memory_fts MATCH ?1 AND e.relative_path IN (SELECT value FROM json_each(?2))",
            )
            .expect("scalar columns for the same bounded pool");
        let mut by_path = BTreeMap::new();
        let mut rows = facts.query((terms.fts(), paths)).expect("relevance inputs");
        while let Some(row) = rows.next().expect("candidate facts") {
            let path = row.get::<_, String>(0).expect("path");
            let confirmed = row
                .get::<_, Option<String>>(5)
                .expect("confirmation column")
                .map(|date| date.parse().expect("UTC confirmation timestamp"));
            let weights = Weights {
                category: row.get(1).expect("category"),
                importance: row.get(2).expect("importance"),
                confidence: row.get(3).expect("confidence"),
                recall_weight: row.get(4).expect("recall weight"),
                confirmed,
                update_unknown: row.get(6).expect("unknown field"),
            };
            let body = row.get_ref(7).expect("bounded FTS body").as_str().expect("text");
            let ranked =
                native.iter().find(|candidate| candidate.path == path).expect("bounded path");
            let passage = terms
                .passage(&format!("{}\n{path}", ranked.title), body, 400)
                .expect("same matcher as production");
            assert_eq!(passage.excerpt, ranked.excerpt);
            let rank = row.get::<_, f64>(8).expect("BM25");
            let rel = 1.0 + f64::from(passage.score) + (-rank).max(0.0);
            assert!(by_path.insert(path, (weights, rel)).is_none());
        }
        let mut scored = native
            .into_iter()
            .map(|row| {
                let (weights, rel) = by_path.remove(&row.path).expect("same FTS rows");
                let mut candidate = Candidate { row, weights, rel };
                candidate.rescore(scoring, now);
                candidate
            })
            .collect::<Vec<_>>();
        scored.sort_by(|a, b| {
            b.row
                .score
                .total_cmp(&a.row.score)
                .then_with(|| b.row.updated_at.cmp(&a.row.updated_at))
                .then_with(|| a.row.path.cmp(&b.row.path))
        });
        scored
    }

    pub(super) fn with_aliases(
        &self,
        query: &str,
        terms: &QueryTerms,
        direct: &[Candidate],
        scoring: Scoring,
        placement: AliasPlacement,
        now: UtcTimestamp,
    ) -> Vec<Candidate> {
        let mut names = BTreeMap::<_, f64>::new();
        for seed in direct.iter().take(2) {
            for name in self
                .index
                .candidate_aliases(&seed.row.path, terms, Some(query))
                .expect("persisted aliases")
            {
                names
                    .entry(name)
                    .and_modify(|score| *score = score.max(seed.row.score))
                    .or_insert(seed.row.score);
            }
        }
        let mut expanded = vec![];
        for (name, parent) in names.into_iter().take(2) {
            let terms = QueryTerms::new(&name);
            if terms.is_empty() {
                continue;
            }
            let mut aliases = self.rank(&terms, 16, scoring, now);
            if let AliasPlacement::Scaled(alpha) = placement {
                for alias in &mut aliases {
                    alias.row.score = alpha * parent;
                }
            }
            expanded.extend(aliases);
        }
        match placement {
            AliasPlacement::Positioned(floor) => {
                let threshold = direct.first().map_or(0.0, |first| first.row.score * floor);
                direct
                    .iter()
                    .take(1)
                    .cloned()
                    .chain(expanded)
                    .chain(direct.iter().skip(1).filter(|c| c.row.score >= threshold).cloned())
                    .collect()
            }
            AliasPlacement::Scaled(_) => {
                let mut merged = direct.to_vec();
                merged.extend(expanded);
                merged.sort_by(|a, b| b.row.score.total_cmp(&a.row.score));
                merged
            }
        }
    }
}

pub(super) fn unique_top(
    candidates: impl IntoIterator<Item = RankedCandidate>,
) -> Vec<RankedCandidate> {
    let mut hashes = BTreeSet::new();
    let mut bodies = BTreeSet::new();
    candidates
        .into_iter()
        .filter(|candidate| {
            hashes.insert(candidate.hash.clone()) && bodies.insert(candidate.body_hash.clone())
        })
        .take(3)
        .collect()
}
