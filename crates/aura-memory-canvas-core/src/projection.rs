use crate::{
    CandidateWork, Edge, Note, NoteKey, Pair, Policy, Relation, Scope, candidate::Candidates,
    evidence::Corpus, relation,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Bound,
};

pub const OWNER_BATCH: usize = 32;
const NOTIFY_BATCH: usize = 64;
const PROPOSALS: usize = 8;
const DISTANCE_BATCH: usize = 512;

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub owners: usize,
    pub dependents: usize,
    pub candidates: CandidateWork,
    pub touched: Vec<Pair>,
}

#[derive(Default)]
struct Owner {
    seen: BTreeSet<NoteKey>,
    proposed: BTreeMap<NoteKey, Edge>,
    inferred: BTreeMap<NoteKey, Inference>,
}

struct Inference {
    versions: [u64; 2],
    old_is_owner: bool,
    strength: f64,
}

struct Calculation {
    key: NoteKey,
    take: VecDeque<NoteKey>,
    seen: BTreeSet<NoteKey>,
    ranked: Vec<(NoteKey, Edge)>,
    inferred: BTreeMap<NoteKey, Inference>,
}

pub struct Projection {
    scope: Scope,
    policy: Policy,
    fingerprint: String,
    notes: BTreeMap<NoteKey, Note>,
    candidates: Candidates,
    corpus: Corpus,
    owners: BTreeMap<NoteKey, Owner>,
    seen_by: BTreeMap<NoteKey, BTreeSet<NoteKey>>,
    work: BTreeSet<NoteKey>,
    calculating: Option<Calculation>,
    mutations: BTreeMap<NoteKey, Option<NoteKey>>,
    changed_terms: BTreeMap<String, Option<NoteKey>>,
    changed_vectors: BTreeMap<crate::candidate::Token, Option<NoteKey>>,
    refresh_corpus: Option<Option<NoteKey>>,
    edges: BTreeMap<Pair, Edge>,
    adjacency: BTreeMap<NoteKey, BTreeSet<NoteKey>>,
    revision: u64,
    segment_cache: crate::segments::SegmentCache,
}

impl Projection {
    pub fn new(scope: Scope, policy: Policy) -> Self {
        let fingerprint = serde_json::to_string(&policy).expect("serializable graph policy");
        Self::profiled(scope, policy, fingerprint)
    }

    pub fn profiled(scope: Scope, policy: Policy, fingerprint: String) -> Self {
        Self {
            scope,
            policy,
            fingerprint,
            notes: BTreeMap::new(),
            candidates: Candidates::default(),
            corpus: Corpus::default(),
            owners: BTreeMap::new(),
            seen_by: BTreeMap::new(),
            work: BTreeSet::new(),
            calculating: None,
            mutations: BTreeMap::new(),
            changed_terms: BTreeMap::new(),
            changed_vectors: BTreeMap::new(),
            refresh_corpus: None,
            edges: BTreeMap::new(),
            adjacency: BTreeMap::new(),
            revision: 0,
            segment_cache: Default::default(),
        }
    }

    pub fn upsert(&mut self, mut note: Note) {
        if !self.scope.contains(&note.key.scope) {
            return;
        }
        let key = note.key.clone();
        note.version = self.notes.get(&key).map_or(0, |known| known.version);
        if self.notes.get(&key) == Some(&note) {
            return;
        }
        let previous = self.notes.remove(&key);
        if let Some(previous) = &previous {
            self.candidates.remove(previous);
        }
        self.update_corpus(&key, previous.as_ref(), Some(&note));
        note.version = self.revision + 1;
        self.candidates.insert(&note);
        self.notes.insert(key.clone(), note);
        self.queue_mutation(key);
    }

    pub fn remove(&mut self, key: &NoteKey) {
        if let Some(note) = self.notes.remove(key) {
            self.update_corpus(key, Some(&note), None);
            self.candidates.remove(&note);
            self.queue_mutation(key.clone());
        }
    }

    fn update_corpus(&mut self, key: &NoteKey, before: Option<&Note>, after: Option<&Note>) {
        let old_bands = before
            .filter(|note| note.active)
            .into_iter()
            .flat_map(|n| crate::candidate::signature(&n.vector))
            .collect::<BTreeSet<_>>();
        let new_bands = after
            .filter(|note| note.active)
            .into_iter()
            .flat_map(|n| crate::candidate::signature(&n.vector))
            .collect::<BTreeSet<_>>();
        for band in old_bands.symmetric_difference(&new_bands) {
            self.changed_vectors.insert(band.clone(), None);
        }
        let before = before.filter(|note| note.active).and_then(|note| note.text.as_deref());
        let after = after.filter(|note| note.active).and_then(|note| note.text.as_deref());
        for term in self.corpus.update(key, before, after) {
            self.changed_terms.insert(term, None);
        }
        if self.corpus.epoch_is_stale(&key.vault) {
            self.corpus.advance_epoch(&key.vault);
            self.refresh_corpus = Some(None);
        }
    }

    fn queue_mutation(&mut self, key: NoteKey) {
        if let Some(partial) = self.calculating.take() {
            self.work.insert(partial.key);
        }
        self.work.insert(key.clone());
        if self.seen_by.contains_key(&key) {
            self.mutations.insert(key, None);
        }
        self.revision += 1;
    }

    pub fn topic_policy(&self) -> Option<&crate::TopicPolicy> {
        self.policy.topic.as_ref()
    }

    fn space(&self) -> Option<&str> {
        self.policy.topic.as_ref().map(|p| p.space.as_str())
    }

    pub fn pending(&self) -> bool {
        !self.work.is_empty()
            || !self.mutations.is_empty()
            || !self.changed_terms.is_empty()
            || !self.changed_vectors.is_empty()
            || self.refresh_corpus.is_some()
            || self.calculating.is_some()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn note(&self, key: &NoteKey) -> Option<&Note> {
        self.notes.get(key)
    }

    pub fn inferred_changes(&self) -> impl Iterator<Item = (&NoteKey, &NoteKey, f64)> {
        self.owners.iter().flat_map(move |(key, owner)| {
            owner.inferred.iter().filter_map(move |(other, item)| {
                let a = self.notes.get(key)?;
                let b = self.notes.get(other)?;
                (a.active && b.active && item.versions == [a.version, b.version]).then_some((
                    if item.old_is_owner { key } else { other },
                    if item.old_is_owner { other } else { key },
                    item.strength,
                ))
            })
        })
    }

    pub fn key_count(&self) -> usize {
        self.notes.len()
    }

    pub fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.edges.values().filter(|edge| self.current(edge))
    }

    pub fn edge(&self, a: &NoteKey, b: &NoteKey) -> Option<&Edge> {
        self.edges.get(&Pair::new(a, b)).filter(|e| self.current(e))
    }

    pub fn adjacent<'a>(&'a self, key: &'a NoteKey) -> impl Iterator<Item = &'a Edge> {
        self.adjacency.get(key).into_iter().flatten().filter_map(move |other| self.edge(key, other))
    }

    pub fn degree(&self, key: &NoteKey) -> usize {
        self.adjacent(key)
            .filter(|edge| {
                self.notes.get(&edge.pair.0).is_some_and(|n| n.active)
                    && self.notes.get(&edge.pair.1).is_some_and(|n| n.active)
            })
            .count()
    }

    fn current(&self, edge: &Edge) -> bool {
        edge.fingerprint == self.fingerprint
            && self.notes.get(&edge.pair.0).is_some_and(|note| {
                note.content_hash == edge.left_hash
                    && note.vector.revision() == edge.vector_stamps[0]
            })
            && self.notes.get(&edge.pair.1).is_some_and(|note| {
                note.content_hash == edge.right_hash
                    && note.vector.revision() == edge.vector_stamps[1]
            })
    }

    fn queue_dependents(&mut self, batch: &mut Batch) {
        if let Some(after) = self.refresh_corpus.take() {
            let bound = after.map_or(Bound::Unbounded, Bound::Excluded);
            let keys = self
                .notes
                .range((bound, Bound::Unbounded))
                .take(NOTIFY_BATCH)
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            if keys.len() == NOTIFY_BATCH {
                self.refresh_corpus = Some(keys.last().cloned());
            }
            batch.dependents += keys.len();
            self.work.extend(keys);
        }
        for _ in 0..NOTIFY_BATCH {
            let room = NOTIFY_BATCH - batch.dependents;
            if room == 0 {
                break;
            }
            if let Some((term, after)) = self.changed_terms.pop_first() {
                let page = page(self.corpus.affected(&term), after, room);
                if page.len() == room {
                    self.changed_terms.insert(term, page.last().cloned());
                }
                batch.dependents += page.len();
                self.work.extend(page);
            } else if let Some((band, after)) = self.changed_vectors.pop_first() {
                let page = page(self.candidates.vector_neighbors(&band), after, room);
                if page.len() == room {
                    self.changed_vectors.insert(band, page.last().cloned());
                }
                batch.dependents += page.len();
                self.work.extend(page);
            } else if let Some((key, after)) = self.mutations.pop_first() {
                let page = page(self.seen_by.get(&key), after, room);
                if page.len() == room {
                    self.mutations.insert(key, page.last().cloned());
                }
                batch.dependents += page.len();
                self.work.extend(page);
            } else {
                break;
            }
        }
    }

    pub fn advance(&mut self) -> Batch {
        let mut batch = Batch::default();
        self.queue_dependents(&mut batch);
        let mut touched = BTreeSet::new();
        for _ in 0..OWNER_BATCH {
            let room = DISTANCE_BATCH.saturating_sub(batch.candidates.distances);
            if room < 64 {
                break;
            }
            // A query visits at most one vector candidate per posting examined.
            // Keep its candidate set independent of the preceding owner's work.
            let Some(mut calculating) = self.calculating.take().or_else(|| {
                (room >= crate::candidate::MAX_POSTINGS)
                    .then(|| self.work.pop_first())
                    .flatten()
                    .map(|key| {
                        self.start(key, &mut batch.candidates, crate::candidate::MAX_POSTINGS)
                    })
            }) else {
                break;
            };
            self.score(&mut calculating, &mut batch.candidates);
            if !calculating.take.is_empty() {
                self.calculating = Some(calculating);
                break;
            }
            self.publish(calculating, &mut touched);
            batch.owners += 1;
        }
        batch.touched = touched.into_iter().collect();
        if batch.owners != 0 {
            self.revision += 1;
        }
        batch
    }

    fn start(&self, key: NoteKey, work: &mut CandidateWork, distances: usize) -> Calculation {
        let Some(note) = self.notes.get(&key) else {
            return Calculation {
                key,
                take: VecDeque::new(),
                seen: BTreeSet::new(),
                ranked: Vec::new(),
                inferred: BTreeMap::new(),
            };
        };
        let (keys, visited) = if note.active {
            self.candidates.query(
                &self.scope,
                note,
                &self.notes,
                &self.corpus,
                self.space(),
                distances,
            )
        } else {
            (Vec::new(), CandidateWork::default())
        };
        work.lookups += visited.lookups;
        work.postings += visited.postings;
        work.distances += visited.distances;
        work.candidates += visited.candidates;
        work.truncated |= visited.truncated;
        let mut seen = keys.iter().cloned().collect::<BTreeSet<_>>();
        seen.extend(
            note.explicit
                .iter()
                .filter(|link| {
                    link.target != key && self.scope.permits(&key.scope, &link.target.scope)
                })
                .map(|link| link.target.clone()),
        );
        Calculation { key, take: keys.into(), seen, ranked: Vec::new(), inferred: BTreeMap::new() }
    }

    fn score(&mut self, item: &mut Calculation, work: &mut CandidateWork) {
        while let Some(other) = item.take.front() {
            let a = &self.notes[&item.key];
            let b = &self.notes[other];
            let required = relation::segment_work(a, b, self.space());
            if work.distances + required > DISTANCE_BATCH {
                break;
            }
            work.distances += required;
            let pair = Pair::new(&item.key, other);
            let prior = self
                .edges
                .get(&pair)
                .filter(|e| self.current(e))
                .and_then(|e| e.auto.get(&Relation::Association));
            let (candidate, change) = relation::evaluate(
                a,
                b,
                &self.corpus,
                &self.policy,
                &self.fingerprint,
                prior,
                &mut self.segment_cache,
            );
            if let Some((left_is_old, strength)) = change {
                item.inferred.insert(
                    other.clone(),
                    Inference {
                        versions: [a.version, b.version],
                        old_is_owner: left_is_old == (candidate.pair.0 == item.key),
                        strength,
                    },
                );
            }
            if !candidate.auto.is_empty() {
                item.ranked.push((other.clone(), candidate));
            }
            item.take.pop_front();
        }
    }

    fn publish(&mut self, mut item: Calculation, touched: &mut BTreeSet<Pair>) {
        let previous = self.owners.remove(&item.key).unwrap_or_default();
        for other in previous.seen.difference(&item.seen) {
            if let Some(set) = self.seen_by.get_mut(other) {
                set.remove(&item.key);
                if set.is_empty() {
                    self.seen_by.remove(other);
                }
            }
        }
        for other in item.seen.difference(&previous.seen) {
            self.seen_by.entry(other.clone()).or_default().insert(item.key.clone());
        }
        let changed = previous.seen.union(&item.seen).cloned().collect::<Vec<_>>();
        item.ranked.sort_by(|(a, left), (b, right)| {
            right.auto[&Relation::Association]
                .core
                .total_cmp(&left.auto[&Relation::Association].core)
                .then_with(|| a.cmp(b))
        });
        if self.notes.contains_key(&item.key) {
            self.owners.insert(
                item.key.clone(),
                Owner {
                    seen: item.seen,
                    proposed: item.ranked.into_iter().take(PROPOSALS).collect(),
                    inferred: item.inferred,
                },
            );
        }
        for other in changed {
            if self.update_edge(&item.key, &other) {
                touched.insert(Pair::new(&item.key, &other));
            }
        }
    }

    fn update_edge(&mut self, a: &NoteKey, b: &NoteKey) -> bool {
        let pair = Pair::new(a, b);
        let next = self.notes.get(a).zip(self.notes.get(b)).and_then(|(left, right)| {
            if !self.scope.permits(&a.scope, &b.scope) {
                return None;
            }
            let proposals = |src, dst| {
                self.owners.get(src)?.proposed.get(dst).filter(|edge| self.current(edge))
            };
            let mut edge = relation::explicit_edge(left, right, &self.fingerprint);
            if let Some(auto) = proposals(a, b).or_else(|| proposals(b, a)) {
                edge.auto = auto.auto.clone();
            }
            (!edge.auto.is_empty() || !edge.explicit.is_empty()).then_some(edge)
        });
        if self.edges.get(&pair) == next.as_ref() {
            return false;
        }
        if let Some(edge) = next {
            self.edges.insert(pair, edge);
            self.adjacency.entry(a.clone()).or_default().insert(b.clone());
            self.adjacency.entry(b.clone()).or_default().insert(a.clone());
        } else {
            self.edges.remove(&pair);
            for (key, other) in [(a, b), (b, a)] {
                if let Some(neighbors) = self.adjacency.get_mut(key) {
                    neighbors.remove(other);
                    if neighbors.is_empty() {
                        self.adjacency.remove(key);
                    }
                }
            }
        }
        true
    }

    pub fn cached_edges(&self) -> Vec<Edge> {
        self.edges().cloned().collect()
    }

    pub fn candidate_work(&self, key: &NoteKey) -> Option<(Vec<NoteKey>, CandidateWork)> {
        self.notes.get(key).map(|note| {
            self.candidates.query(
                &self.scope,
                note,
                &self.notes,
                &self.corpus,
                self.space(),
                DISTANCE_BATCH,
            )
        })
    }

    pub fn restore_edges(&mut self, edges: Vec<Edge>) {
        for edge in edges {
            if !self.current(&edge)
                || edge.pair.0 == edge.pair.1
                || !self.scope.permits(&edge.pair.0.scope, &edge.pair.1.scope)
            {
                continue;
            }
            let pair = edge.pair.clone();
            self.work.extend([pair.0.clone(), pair.1.clone()]);
            for (key, other) in [(&pair.0, &pair.1), (&pair.1, &pair.0)] {
                self.adjacency.entry(key.clone()).or_default().insert(other.clone());
            }
            self.edges.insert(pair, edge);
        }
    }
}

fn page(set: Option<&BTreeSet<NoteKey>>, after: Option<NoteKey>, limit: usize) -> Vec<NoteKey> {
    let bound = after.map_or(Bound::Unbounded, Bound::Excluded);
    set.into_iter()
        .flat_map(|set| set.range((bound.clone(), Bound::Unbounded)))
        .take(limit)
        .cloned()
        .collect()
}
