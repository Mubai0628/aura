use crate::adapter::{self as ad, Note};
use aura_memory_association_core::{
    association as a, clustering as c,
    index::{Budget, CandidateIndex, Key},
    retrieval as r, text as t, weights as w,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    time::Instant,
};
#[derive(Clone)]
struct Edge {
    left: usize,
    right: usize,
    semantic: a::MultiChunkScore,
    word: a::WordScore,
    core: f64,
}
fn num(config: &Value, name: &str, default: f64) -> f64 {
    config.get(name).and_then(Value::as_f64).unwrap_or(default)
}
fn config(space: &str, raw: &Value, chunks: &a::MultiChunkConfig) -> a::AssociationConfig {
    let mut cfg = a::AssociationConfig::experimental(space, chunks);
    cfg.semantic_profile.as_mut().expect("fixture result").threshold_on =
        num(raw, "association_on", 0.82);
    cfg.semantic_profile.as_mut().expect("fixture result").threshold_off =
        num(raw, "association_off", 0.78);
    cfg.word_only_threshold_on = num(raw, "word_only_on", 0.86);
    cfg.word_only_threshold_off = num(raw, "word_only_off", 0.82);
    cfg
}
fn pair(
    l: &Note,
    r: &Note,
    mc: &a::MultiChunkConfig,
    cfg: &a::AssociationConfig,
) -> Result<(a::MultiChunkScore, a::AssociationScore), String> {
    let words = ad::words(l, r);
    let sim = a::score_chunks(
        &l.chunks,
        &r.chunks,
        l.features.content_fingerprint,
        r.features.content_fingerprint,
        mc,
        256,
    )
    .map_err(|e| format!("chunks: {e:?}"))?;
    let score = a::score_association(
        &a::AssociationInput {
            left_input_revision: l.features.content_fingerprint,
            right_input_revision: r.features.content_fingerprint,
            words: &words,
            semantic: a::SemanticInput::Ready(&sim),
            context: ad::context(l, r),
            left_multiplier: 1.,
            right_multiplier: 1.,
            user_hidden: false,
            was_base_connected: false,
        },
        cfg,
    )
    .map_err(|e| format!("association: {e:?}"))?;
    Ok((sim, score))
}
fn date_day(s: &str) -> Option<i64> {
    let mut y = s.get(..4)?.parse::<i64>().ok()?;
    let m = s.get(5..7)?.parse::<i64>().ok()?;
    let d = s.get(8..10)?.parse::<i64>().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    y -= i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    Some(era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + d - 1 - 719468)
}
fn day(v: &Value, k: &str) -> Option<i64> {
    v.get(k).and_then(Value::as_i64).or_else(|| date_day(v.get(k).and_then(Value::as_str)?))
}
fn weight(
    n: &Note,
    degree: usize,
    mean: f64,
    newer: w::NewerEvidence,
    historical: bool,
    all_archive: bool,
) -> w::WeightOutput {
    let sources: Vec<_> = n.raw["source_sessions"]
        .as_array()
        .map(|ss| {
            ss.iter()
                .map(|s| w::SourceArchive {
                    session_id: ad::hash(&s.to_string()),
                    state: if all_archive {
                        w::SourceState::Archived
                    } else {
                        w::SourceState::Active
                    },
                })
                .collect()
        })
        .unwrap_or_default();
    let modified = day(&n.raw, "modified_day")
        .or_else(|| day(&n.raw, "updated_at"))
        .or_else(|| day(&n.raw, "modified_at"))
        .or_else(|| day(&n.raw, "created_at"));
    let created = day(&n.raw, "created_day").or_else(|| day(&n.raw, "created_at"));
    let status = ad::string(&n.raw, "status");
    let eligible = !matches!(status.as_str(), "forgotten" | "archived")
        && (status != "superseded" || historical);
    w::calculate(
        &w::WeightInput {
            evaluation_day: date_day("2026-11-30").expect("fixture result"),
            created_day: created,
            content_modified_day: modified,
            reference_degree: degree,
            reference_mean_strength: mean,
            recall_events: &[],
            sources: &sources,
            newer,
            historical_query: historical,
            eligible,
            always_include: n.raw["always_include"].as_bool().unwrap_or(false),
        },
        w::WeightConfig::default(),
    )
    .expect("fixture result")
}
type ReferenceGraph = (Vec<(usize, f64)>, Vec<(usize, usize, f64)>, Value);

fn graph_stats(
    notes: &[Note],
    edges: &[Edge],
    offers: usize,
    threshold: f64,
    weights: Option<&[w::WeightOutput]>,
) -> ReferenceGraph {
    let mut proposed = vec![Vec::<(usize, f64)>::new(); notes.len()];
    for edge in edges {
        let factor = weights
            .map(|ws| (ws[edge.left].association_factor * ws[edge.right].association_factor).sqrt())
            .unwrap_or(1.);
        let score = edge.core * factor;
        if score >= threshold {
            proposed[edge.left].push((edge.right, score));
            proposed[edge.right].push((edge.left, score));
        }
    }
    let mut pairs = BTreeMap::new();
    for (i, ps) in proposed.iter_mut().enumerate() {
        ps.sort_by(|a, b| b.1.total_cmp(&a.1).then(notes[a.0].id.cmp(&notes[b.0].id)));
        ps.truncate(offers);
        for (j, s) in ps {
            pairs.insert((i.min(*j), i.max(*j)), *s);
        }
    }
    let mut refs = vec![(0, 0.); notes.len()];
    let mut parent: Vec<_> = (0..notes.len()).collect();
    fn root(p: &mut [usize], mut a: usize) -> usize {
        while p[a] != a {
            p[a] = p[p[a]];
            a = p[a]
        }
        a
    }
    for (&(i, j), &s) in &pairs {
        refs[i].0 += 1;
        refs[j].0 += 1;
        refs[i].1 += s;
        refs[j].1 += s;
        let ri = root(&mut parent, i);
        let rj = root(&mut parent, j);
        parent[ri] = rj;
    }
    let mut sizes = BTreeMap::new();
    for i in 0..notes.len() {
        *sizes.entry(root(&mut parent, i)).or_insert(0usize) += 1;
    }
    for (degree, strength) in &mut refs {
        if *degree > 0 {
            *strength /= *degree as f64
        }
    }
    let mut degrees: Vec<_> = refs.iter().map(|r| r.0).collect();
    degrees.sort_unstable();
    let stats = json!({"nodes":notes.len(),"edges":pairs.len(),"degree_p50":degrees.get(degrees.len()/2),"degree_p95":degrees.get(degrees.len()*95/100),
  "degree_max":degrees.last(),"largest_component":sizes.values().max(),"proposal_limit":offers,"edge_policy":"union of per-owner top-eight proposals"});
    (refs, pairs.into_iter().map(|((i, j), s)| (i, j, s)).collect(), stats)
}
pub fn evaluate(data: &Value, raw: &Value) -> Result<Value, Box<dyn Error>> {
    if let Some(expected) = raw["space_id"].as_str()
        && expected != ad::string(data, "space_id")
    {
        return Err("calibrated profile embedding space mismatch".into());
    }
    let start = Instant::now();
    let engine =
        t::TextEngine::bundled(t::TextConfig::default()).map_err(|e| format!("text init {e:?}"))?;
    let notes = ad::prepare(
        data,
        &engine,
        &t::RarityConfig { minimum_score: num(raw, "rare_minimum", 0.80), maximum_mentions: 128 },
    )?;
    let byid: BTreeMap<_, _> = notes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
    let mc = a::MultiChunkConfig {
        top_two_weight: num(raw, "chunk_top_two_weight", 0.5),
        ..a::MultiChunkConfig::default()
    };
    let cfg = config(&ad::string(data, "space_id"), raw, &mc);
    let mut uc = a::UpdateHintConfig::experimental(ad::string(data, "space_id"), &mc);
    uc.semantic_profile.threshold_on = num(raw, "update_on", 0.90);
    uc.semantic_profile.threshold_off = uc.semantic_profile.threshold_on;
    uc.minimum_bidirectional_coverage = num(raw, "update_coverage", 0.80);
    uc.minimum_lexical_overlap = num(raw, "update_lexical", 0.65);
    let mut indices: BTreeMap<String, CandidateIndex> = BTreeMap::new();
    for n in &notes {
        indices
            .entry(n.view.clone())
            .or_insert_with(|| CandidateIndex::new(None))
            .upsert(n.record())?;
    }
    let mut candidate_pairs = BTreeSet::new();
    let mut counters = [0usize; 3];
    let mut truncated = 0;
    let keylookup: BTreeMap<_, _> =
        notes.iter().enumerate().map(|(i, n)| ((n.view.clone(), n.key), i)).collect();
    for (i, n) in notes.iter().enumerate() {
        let found = indices[&n.view].query(&n.record(), Budget::default());
        counters[0] += found.lookups;
        counters[1] += found.posting_visits;
        counters[2] += found.distances;
        if found.truncated {
            truncated += 1
        }
        for x in found.candidates {
            let j = keylookup[&(n.view.clone(), x.key)];
            if i != j {
                candidate_pairs.insert((i.min(j), i.max(j)));
            }
        }
    }
    let mut edges = Vec::new();
    let mut a5distances = 0;
    for &(i, j) in &candidate_pairs {
        let (s, v) = pair(&notes[i], &notes[j], &mc, &cfg)?;
        a5distances += s.distance_evaluations;
        edges.push(Edge { left: i, right: j, semantic: s, word: v.words, core: v.core_score });
    }
    let threshold = cfg.semantic_profile.as_ref().expect("fixture result").threshold_on;
    let (refs, _, base_graph) = graph_stats(&notes, &edges, 8, threshold, None);
    let mut newer = vec![w::NewerEvidence::None; notes.len()];
    // Writer metadata and computed A10 only. Gold labels never enter features.
    for n in &notes {
        for field in ["changes_note_id", "changed_from"] {
            if let Some(s) = n.raw.get(field).and_then(Value::as_str)
                && let Some(&i) = byid.get(s)
            {
                newer[i] = w::NewerEvidence::ExplicitChange;
            }
        }
        if let Some(s) = n.raw["model_semantic_choice"]["changes_statement_of"].as_str()
            && let Some(&i) = byid.get(s)
        {
            newer[i] = w::NewerEvidence::ExplicitChange;
        }
    }
    for e in &edges {
        let l = &notes[e.left];
        let rr = &notes[e.right];
        let lt = l.targets();
        let rt = rr.targets();
        let hint = a::score_update_hint(
            &a::UpdateHintInput {
                left_input_revision: l.features.content_fingerprint,
                right_input_revision: rr.features.content_fingerprint,
                same_vault: l.key.vault == rr.key.vault,
                semantic: a::SemanticInput::Ready(&e.semantic),
                word_score: &e.word,
                lexical_overlap: l.lexical(rr),
                literal_content_equal: !l.body.trim().is_empty()
                    && l.features.content_fingerprint == rr.features.content_fingerprint,
                preservation_cue: ad::preservation(l, rr),
                left_targets: &lt,
                right_targets: &rt,
            },
            &uc,
        )
        .map_err(|e| format!("update {e:?}"))?;
        if hint.suggest() {
            let ld = day(&l.raw, "modified_day").or_else(|| day(&l.raw, "created_at"));
            let rd = day(&rr.raw, "modified_day").or_else(|| day(&rr.raw, "created_at"));
            if let (Some(ld), Some(rd)) = (ld, rd) {
                let older = if ld < rd {
                    Some(e.left)
                } else if rd < ld {
                    Some(e.right)
                } else {
                    None
                };
                if let Some(old) = older
                    && newer[old] != w::NewerEvidence::ExplicitChange
                {
                    newer[old] = w::NewerEvidence::Inferred { strength: hint.rank_score };
                }
            }
        }
    }
    let weights: Vec<_> = notes
        .iter()
        .enumerate()
        .map(|(i, n)| weight(n, refs[i].0, refs[i].1, newer[i], false, false))
        .collect();
    let (_, graph, weighted_graph) = graph_stats(&notes, &edges, 8, threshold, Some(&weights));
    let selected_pairs: BTreeSet<_> = graph.iter().map(|(i, j, _)| (*i, *j)).collect();
    let mut pair_results = Vec::new();
    for p in data["pairs"].as_array().unwrap_or(&Vec::new()) {
        let lid = ad::string(p, "left_id");
        let rid = ad::string(p, "right_id");
        let (Some(&i), Some(&j)) = (byid.get(&lid), byid.get(&rid)) else {
            return Err(format!("pair references unavailable notes {lid} {rid}").into());
        };
        let l = &notes[i];
        let rr = &notes[j];
        let (s, v) = pair(l, rr, &mc, &cfg)?;
        let word = ad::words(l, rr);
        let lt = l.targets();
        let rt = rr.targets();
        let hint = a::score_update_hint(
            &a::UpdateHintInput {
                left_input_revision: l.features.content_fingerprint,
                right_input_revision: rr.features.content_fingerprint,
                same_vault: l.key.vault == rr.key.vault,
                semantic: a::SemanticInput::Ready(&s),
                word_score: &v.words,
                lexical_overlap: l.lexical(rr),
                literal_content_equal: !l.body.trim().is_empty()
                    && l.features.content_fingerprint == rr.features.content_fingerprint,
                preservation_cue: ad::preservation(l, rr),
                left_targets: &lt,
                right_targets: &rt,
            },
            &uc,
        )
        .map_err(|e| format!("hint pair {e:?}"))?;
        let wo = a::score_association(
            &a::AssociationInput {
                left_input_revision: l.features.content_fingerprint,
                right_input_revision: rr.features.content_fingerprint,
                words: &word,
                semantic: a::SemanticInput::Disabled,
                context: ad::context(l, rr),
                left_multiplier: 1.,
                right_multiplier: 1.,
                user_hidden: false,
                was_base_connected: false,
            },
            &cfg,
        )
        .map_err(|e| format!("word only {e:?}"))?;
        let avg = match (&l.mean, &rr.mean) {
            (Some(a), Some(b)) => c::cosine(a, b),
            _ => None,
        };
        let weighted = v.core_score * w::pair_multiplier(&weights[i], &weights[j]);
        pair_results.push(json!({"fixture":p,"candidate_found":candidate_pairs.contains(&(i.min(j),i.max(j))),"in_graph":selected_pairs.contains(&(i.min(j),i.max(j))),"mean_cosine":avg,"max_cosine":s.best_pair.cosine,"balanced":s.affinity,
   "left_coverage":s.left_coverage,"right_coverage":s.right_coverage,"top_two":s.disjoint_top_two,"rare_word":v.rare_word_score,"core":v.core_score,
   "weighted":weighted,"predicted":weighted>=threshold,"word_only_predicted":wo.connected(),"distance_evaluations":s.distance_evaluations,
   "sampled":s.sampled,"best_pair":{"left_index":s.best_pair.left_index,"right_index":s.best_pair.right_index,"cosine":s.best_pair.cosine},
   "shared_terms":v.words.independent_terms.iter().map(|x|json!({"term":x.canonical,"strength":x.strength,"kind":format!("{:?}",x.kind)})).collect::<Vec<_>>(),
   "common_terms":v.words.common_terms,"lexical_overlap":l.lexical(rr),"update_suggest":hint.suggest(),"update_decision":format!("{:?}",hint.decision),
   "update_score":hint.rank_score,"typed_anchor":hint.typed_anchor,"typed_mismatch":hint.mismatched_kind.map(|x|format!("{:?}",x)),
   "left_weight":weights[i].recall_weight,"right_weight":weights[j].recall_weight}));
    }
    let mut note_results = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        let before = &weights[i];
        let archived = weight(n, refs[i].0, refs[i].1, newer[i], false, true);
        let restored = weight(n, refs[i].0, refs[i].1, newer[i], false, false);
        note_results.push(json!({"id":n.id,"view":n.view,"vault":n.key.vault,"token_count":n.features.tokens.len(),"content_fingerprint":n.features.content_fingerprint,
   "rare_mentions":n.rare.mentions.iter().map(|x|json!({"canonical":x.canonical,"surface":x.surface,"span":ad::span_json(x.span),"score":x.score,"surface_score":x.surface_score,
    "rarity":x.rarity,"df":x.df,"type_guess":x.type_guess.map(|x|format!("{:?}",x)),"reasons":x.reasons})).collect::<Vec<_>>(),
   "common_terms":n.rare.common_terms.iter().map(|x|x.canonical.clone()).collect::<Vec<_>>(),"truncated":n.features.truncated||n.rare.truncated,
   "weight":before.recall_weight,"archive_weight":archived.recall_weight,"archive_factor":archived.archive_factor,
   "restore_exact":before.recall_weight.to_bits()==restored.recall_weight.to_bits()&&before.association_factor.to_bits()==restored.association_factor.to_bits(),
   "degree":refs[i].0,"graph_bonus":before.graph_bonus,"newer":format!("{:?}",newer[i])}));
    }
    let paragraph_key = |n: &Note, ch: &a::ChunkEmbedding| {
        ch.span.and_then(|s| n.body.get(s.start..s.end)).unwrap_or("").trim().to_string()
    };
    let mut paragraph_df: BTreeMap<(String, u64, String), usize> = BTreeMap::new();
    for n in &notes {
        let unique: BTreeSet<_> = n.chunks.chunks.iter().map(|ch| paragraph_key(n, ch)).collect();
        for p in unique {
            *paragraph_df.entry((n.view.clone(), n.key.vault, p)).or_default() += 1;
        }
    }
    let mut topic_vectors = Vec::new();
    let mut topic_partial = 0;
    for n in &notes {
        let inputs: Vec<_> = n
            .chunks
            .chunks
            .iter()
            .map(|ch| c::TopicChunk {
                vector: &ch.vector,
                document_frequency: paragraph_df
                    [&(n.view.clone(), n.key.vault, paragraph_key(n, ch))],
            })
            .collect();
        let topic =
            c::topic_vector(&inputs, n.n, 64).map_err(|e| format!("topic representation {e:?}"))?;
        if topic.partial {
            topic_partial += 1
        }
        topic_vectors.push(topic.vector);
    }
    let mut cluster_results = Vec::new();
    let mut groups: BTreeMap<(String, u64), Vec<usize>> = BTreeMap::new();
    for (i, n) in notes.iter().enumerate() {
        groups.entry((n.view.clone(), n.key.vault)).or_default().push(i);
    }
    for ((view, vault), ids) in groups {
        let dim = ids.iter().find_map(|i| notes[*i].mean.as_ref().map(Vec::len)).unwrap_or(384);
        let mut cl = c::Clusterer::new(
            vault,
            &ad::string(data, "space_id"),
            dim,
            c::ClusterConfig {
                join_cosine: num(raw, "cluster_join", 0.70),
                min_members: raw["cluster_min_members"].as_u64().unwrap_or(3) as usize,
                ..c::ClusterConfig::default()
            },
        )?;
        cl.defer_initial_names();
        let base = (ids.len() * 100 / 110).max(1);
        let plus_one = (base + base.div_ceil(100)).min(ids.len());
        let mut snapshot = Vec::new();
        for (pos, &i) in ids.iter().enumerate() {
            let n = &notes[i];
            let v = if ad::string(raw, "cluster_representation") == "mean" {
                n.mean.as_deref()
            } else {
                Some(topic_vectors[i].as_slice())
            };
            cl.upsert(
                n.key.id,
                &n.chunks.space_id,
                v,
                &n.terms.iter().cloned().collect::<Vec<_>>(),
            )?;
            if pos + 1 == base || pos + 1 == plus_one || pos + 1 == ids.len() {
                cl.publish_ready_names();
                snapshot.push(json!({"size":pos+1,"tags":cl.tags().iter().map(|t|json!({"id":t.id,"name":t.name,"pending_name":t.naming_pending,
    "members":t.members.iter().map(|(id,w)|json!({"id":notes[keylookup[&(view.clone(),Key{vault,id:*id})]].id,"cosine":w})).collect::<Vec<_>>()})).collect::<Vec<_>>()}));
            }
        }
        cluster_results.push(json!({"view":view,"vault":vault,"base":base,"plus_one":plus_one,"snapshots":snapshot,"active_microclusters":cl.cluster_count(),"topic_partial_notes":topic_partial}));
    }
    let mut adjacency: Vec<Vec<(usize, f64)>> = vec![vec![]; notes.len()];
    for &(i, j, s) in &graph {
        adjacency[i].push((j, s));
        adjacency[j].push((i, s));
    }
    let mut queries = Vec::new();
    for q in data["queries"].as_array().unwrap_or(&Vec::new()) {
        let view = ad::view(q);
        let qvec = ad::vector(&q["mean_vector"]);
        let historical =
            q["historical"].as_bool().unwrap_or(false) || ad::string(q, "mode") == "historical";
        let mut direct = Vec::new();
        let mut relevant = BTreeMap::new();
        if let Some(hits) = q["direct_hits"].as_array() {
            for h in hits {
                let id = ad::string(h, "note_id");
                if let Some(&i) = byid.get(&id)
                    && notes[i].view == view
                {
                    relevant.insert(i, h["relevance"].as_f64().unwrap_or(0.));
                }
            }
        } else {
            for (i, n) in notes.iter().enumerate().filter(|(_, n)| n.view == view) {
                let sim = match (&qvec, &n.mean) {
                    (Some(a), Some(b)) => c::cosine(a, b).unwrap_or(0.).max(0.),
                    _ => 0.,
                };
                relevant.insert(i, sim);
            }
        }
        let mut all: Vec<_> = relevant.iter().map(|(&i, &s)| (i, s)).collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1).then(notes[a.0].id.cmp(&notes[b.0].id)));
        all.truncate(16);
        let qw: Vec<_> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| weight(n, refs[i].0, refs[i].1, newer[i], historical, false))
            .collect();
        for (i, s) in all {
            if qw[i].eligible {
                direct.push(r::DirectHit {
                    key: notes[i].key,
                    relevance: s,
                    weight: qw[i].recall_weight,
                })
            }
        }
        let mut related = Vec::new();
        let min_query = num(raw, "recall_query_min", 0.45);
        for seed in direct.iter().take(3) {
            let i = keylookup[&(view.clone(), seed.key)];
            for &(j, assoc) in &adjacency[i] {
                if let Some(pool) = q["candidate_ids"].as_array()
                    && !pool.iter().any(|s| s.as_str() == Some(notes[j].id.as_str()))
                {
                    continue;
                }
                let sim = match (&qvec, &notes[j].mean) {
                    (Some(a), Some(b)) => c::cosine(a, b).unwrap_or(0.).max(0.),
                    _ => 0.,
                };
                let rel = relevant.get(&j).copied().unwrap_or(sim);
                related.push(r::RelatedHit {
                    seed: seed.key,
                    key: notes[j].key,
                    association: assoc,
                    query_relevance: rel,
                    weight: qw[j].recall_weight,
                    hidden: false,
                    eligible: qw[j].eligible && sim >= min_query,
                });
            }
        }
        let rc = r::RetrievalConfig {
            graph_bonus: num(raw, "recall_graph_bonus", 0.08),
            min_association: threshold,
            min_query_relevance: min_query,
            weight_strength: num(raw, "recall_weight_strength", 0.20),
            ..r::RetrievalConfig::default()
        };
        let serialize = |hits: Vec<r::RankedHit>| {
            hits.iter().map(|h|json!({"id":notes[keylookup[&(view.clone(),h.key)]].id,"score":h.score,
    "related_from":h.related_from.map(|k|notes[keylookup[&(view.clone(),k)]].id.clone()),"association_from":h.association_from.map(|k|notes[keylookup[&(view.clone(),k)]].id.clone())})).collect::<Vec<_>>()
        };
        queries.push(json!({"fixture":q,"baseline":serialize(r::rank(&direct,&[],r::RetrievalConfig{weight_strength:0.,..rc})?),
   "weights":serialize(r::rank(&direct,&[],rc)?),"graph":serialize(r::rank(&direct,&related,r::RetrievalConfig{weight_strength:0.,..rc})?),"combined":serialize(r::rank(&direct,&related,rc)?)}));
    }
    let mut challenge_features = Vec::new();
    let mut challenge_df: BTreeMap<String, t::VaultDf> = BTreeMap::new();
    for ch in data["token_challenges"].as_array().unwrap_or(&Vec::new()) {
        let id = ad::string(ch, "id");
        let variant = ad::string(ch, "variant");
        let f = engine
            .extract(&ad::string(ch, "title"), &ad::string(ch, "body"))
            .map_err(|e| format!("challenge {e:?}"))?;
        challenge_df
            .entry(variant.clone())
            .or_insert_with(|| t::VaultDf::new(ad::hash(&variant)))
            .upsert(ad::hash(&id), &f)
            .map_err(|e| format!("challenge df {e:?}"))?;
        challenge_features.push((ch.clone(), id, variant, f));
    }
    let mut challenge_results = Vec::new();
    for (ch, id, variant, f) in challenge_features {
        let out = t::identify_rare(
            &f,
            &challenge_df[&variant],
            &t::RarityConfig {
                minimum_score: num(raw, "rare_minimum", 0.80),
                maximum_mentions: 128,
            },
        )
        .map_err(|e| format!("challenge rare {e:?}"))?;
        challenge_results.push(json!({"id":id,"fixture":ch,"mentions":out.mentions.iter().map(|m|json!({"surface":m.surface,"canonical":m.canonical,"span":ad::span_json(m.span),"score":m.score,"type_guess":m.type_guess.map(|x|format!("{:?}",x))})).collect::<Vec<_>>(),
   "engineering_tokens":f.tokens.iter().filter(|x|x.kind.is_engineering()).map(|m|json!({"surface":m.surface,"canonical":m.canonical,"span":ad::span_json(m.span)})).collect::<Vec<_>>(),"excluded_ranges":f.excluded_ranges.iter().map(|s|ad::span_json(*s)).collect::<Vec<_>>(),"truncated":f.truncated||out.truncated}));
    }
    let mut state_checks = Vec::new();
    for check in data["weight_state_checks"].as_array().unwrap_or(&Vec::new()) {
        let id = ad::string(check, "note_id");
        let Some(&i) = byid.get(&id) else { continue };
        let n = &notes[i];
        let mut states = Vec::new();
        for snapshot in check["snapshots"].as_array().unwrap_or(&Vec::new()) {
            let archived: BTreeSet<_> = snapshot["archived_sessions"]
                .as_array()
                .unwrap_or(&Vec::new())
                .iter()
                .map(Value::to_string)
                .collect();
            let sources: Vec<_> = snapshot["source_sessions"]
                .as_array()
                .unwrap_or(&Vec::new())
                .iter()
                .map(|x| w::SourceArchive {
                    session_id: ad::hash(&x.to_string()),
                    state: if archived.contains(&x.to_string()) {
                        w::SourceState::Archived
                    } else {
                        w::SourceState::Active
                    },
                })
                .collect();
            let calculate = || {
                w::calculate(
                    &w::WeightInput {
                        evaluation_day: date_day("2026-11-30").expect("fixture result"),
                        created_day: day(&n.raw, "created_at"),
                        content_modified_day: day(&n.raw, "updated_at"),
                        reference_degree: refs[i].0,
                        reference_mean_strength: refs[i].1,
                        recall_events: &[],
                        sources: &sources,
                        newer: newer[i],
                        historical_query: false,
                        eligible: true,
                        always_include: false,
                    },
                    w::WeightConfig::default(),
                )
                .expect("fixture result")
            };
            let out = calculate();
            let repeated = calculate();
            states.push(json!({"name":snapshot["name"],"recall":out.recall_weight,"recall_bits":out.recall_weight.to_bits(),"association":out.association_factor,"archive":out.archive_factor,"idempotent":out.recall_weight.to_bits()==repeated.recall_weight.to_bits()}));
        }
        state_checks.push(json!({"fixture":check,"states":states}));
    }
    let result = json!({"schema":"aura-native-experiment-v2","config":raw,"space_id":ad::string(data,"space_id"),"association_fingerprint":cfg.fingerprint(),"update_fingerprint":uc.fingerprint(),
  "elapsed_seconds":start.elapsed().as_secs_f64(),"note_count":notes.len(),"pair_count":pair_results.len(),"graph":weighted_graph,"base_graph":base_graph,
  "candidate_counters":{"lookups":counters[0],"posting_visits":counters[1],"mean_vector_distances":counters[2],"a5_distances":a5distances,"nodes_truncated":truncated,"candidate_pairs":candidate_pairs.len()},
  "pairs":pair_results,"notes":note_results,"clustering":cluster_results,"queries":queries,"token_challenges":challenge_results,"weight_state_checks":state_checks});
    Ok(result)
}
