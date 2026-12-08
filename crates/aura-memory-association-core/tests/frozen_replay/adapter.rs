use aura_memory_association_core::{
    association as a,
    clustering::normalized,
    index::{Key, Record, Scope},
    text as t,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn string(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
        v.get(k).filter(|x| !x.is_null()).map(Value::to_string).unwrap_or_default()
    })
}
pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}
pub fn vector(v: &Value) -> Option<Vec<f32>> {
    v.as_array().and_then(|a| a.iter().map(|x| x.as_f64().map(|v| v as f32)).collect())
}
pub fn view(v: &Value) -> String {
    let x = string(v, "view");
    if x.is_empty() {
        let x = string(v, "variant_id");
        if x.is_empty() { "0".into() } else { x }
    } else {
        x
    }
}
pub fn vault(v: &Value) -> u64 {
    let x = string(v, "vault");
    if x.is_empty() { 1 } else { hash(&x) }
}
pub fn token_span(s: t::Utf8Span) -> a::Utf8Span {
    a::Utf8Span {
        field: match s.field {
            t::TextField::Title => a::TextField::Title,
            t::TextField::Body => a::TextField::Body,
        },
        start: s.start,
        end: s.end,
    }
}
pub fn span_json(s: t::Utf8Span) -> Value {
    json!({"field":format!("{:?}",s.field).to_lowercase(),"start":s.start,"end":s.end})
}

#[derive(Clone)]
pub struct Note {
    pub id: String,
    pub key: Key,
    pub view: String,
    pub title: String,
    pub body: String,
    pub raw: Value,
    pub features: t::TextFeatures,
    pub rare: t::RareOutput,
    pub terms: BTreeSet<String>,
    pub chunks: a::ChunkSet,
    pub mean: Option<Vec<f32>>,
    pub df: BTreeMap<String, usize>,
    pub n: usize,
}
impl Note {
    pub fn record(&self) -> Record {
        Record {
            key: self.key,
            scope: Scope::Global,
            revision: self.features.content_fingerprint,
            terms: self.terms.iter().take(512).cloned().collect(),
            vector: self.mean.clone(),
            space: self.chunks.space_id.clone(),
        }
    }
    pub fn lexical(&self, other: &Self) -> f64 {
        let intersection = self.terms.intersection(&other.terms).count();
        let den = self.terms.len().min(other.terms.len());
        if den == 0 { 0. } else { intersection as f64 / den as f64 }
    }
    pub fn targets(&self) -> Vec<a::TypedTarget> {
        // Only syntactically delimited engineering objects can become primary.
        // Never use a fixture's gold object/slot/topic labels as algorithm features.
        let mut result = Vec::new();
        for token in &self.features.tokens {
            let kind = match token.kind {
                t::TokenKind::Path => a::TargetKind::FilePath,
                t::TokenKind::CodeSymbol => a::TargetKind::QualifiedSymbol,
                t::TokenKind::Url => a::TargetKind::Url,
                t::TokenKind::Email => a::TargetKind::Email,
                t::TokenKind::Issue => a::TargetKind::Ticket,
                _ => continue,
            };
            let source = match token.span.field {
                t::TextField::Title => &self.title,
                t::TextField::Body => &self.body,
            };
            let before = &source[..token.span.start];
            let after = &source[token.span.end..];
            let explicit = token.span.field == t::TextField::Title
                || (before.ends_with('`') && after.starts_with('`'));
            // Association normalization is not identity canonicalization. Preserve
            // spelling/case for conservative update-target comparison (Rust symbols,
            // URL paths and case-sensitive files may distinguish it).
            if explicit {
                result.push(a::TypedTarget {
                    kind,
                    namespace: "note-primary-engineering".into(),
                    value: token.surface.clone(),
                    primary: true,
                });
            }
        }
        result.sort_by(|x, y| x.value.cmp(&y.value));
        result.dedup_by(|x, y| x.kind == y.kind && x.value == y.value);
        result
    }
}
pub fn chunk_set(raw: &Value, space: &str, rev: u64) -> a::ChunkSet {
    let mut chunks = Vec::new();
    if let Some(arr) = raw.get("chunks").and_then(Value::as_array) {
        for (i, c) in arr.iter().enumerate() {
            if let Some(vector) = vector(&c["vector"]) {
                let revision = c["revision"].as_u64().unwrap_or(i as u64 + 1);
                chunks.push(a::ChunkEmbedding {
                    chunk_id: i as u64,
                    input_revision: revision,
                    embedding_input_revision: revision,
                    vector,
                    token_count: c["token_count"].as_u64().unwrap_or(1) as usize,
                    span: Some(a::Utf8Span {
                        field: a::TextField::Body,
                        start: c["span_start"].as_u64().unwrap_or(0) as usize,
                        end: c["span_end"].as_u64().unwrap_or(0) as usize,
                    }),
                });
            }
        }
    }
    a::ChunkSet { space_id: space.into(), note_input_revision: rev, chunks }
}
pub fn prepare(
    data: &Value,
    engine: &t::TextEngine,
    rare_cfg: &t::RarityConfig,
) -> Result<Vec<Note>, String> {
    let space = string(data, "space_id");
    let rows = data["notes"].as_array().ok_or("notes missing")?;
    let mut dfs: BTreeMap<(String, u64), t::VaultDf> = BTreeMap::new();
    let mut prelim = Vec::new();
    let mut ids = BTreeSet::new();
    for raw in rows {
        let id = string(raw, "id");
        if !ids.insert(id.clone()) {
            return Err(format!("duplicate note id {id}"));
        }
        let title = string(raw, "title");
        let body = string(raw, "body");
        let features = engine.extract(&title, &body).map_err(|e| format!("text {id}: {e:?}"))?;
        let v = view(raw);
        let vault = vault(raw);
        let key = Key { vault, id: hash(&id) };
        dfs.entry((v.clone(), vault))
            .or_insert_with(|| t::VaultDf::new(vault))
            .upsert(key.id, &features)
            .map_err(|e| format!("df: {e:?}"))?;
        prelim.push((raw, id, title, body, v, key, features));
    }
    let mut notes = Vec::new();
    for (raw, id, title, body, v, key, features) in prelim {
        let stats = &dfs[&(v.clone(), key.vault)];
        let rare =
            t::identify_rare(&features, stats, rare_cfg).map_err(|e| format!("rare: {e:?}"))?;
        let terms = features.unique_terms();
        let df = terms.iter().map(|s| (s.clone(), stats.frequency(s))).collect();
        let chunks = chunk_set(raw, &space, features.content_fingerprint);
        let mean = vector(&raw["mean_vector"]).and_then(|v| normalized(&v));
        notes.push(Note {
            id,
            key,
            view: v,
            title,
            body,
            raw: raw.clone(),
            features,
            rare,
            terms,
            chunks,
            mean,
            df,
            n: stats.document_count(),
        });
    }
    Ok(notes)
}
pub fn words(left: &Note, right: &Note) -> a::WordEvidenceBatch {
    let mut terms = Vec::new();
    for canonical in left.terms.intersection(&right.terms) {
        let side = |n: &Note| {
            let rare: Vec<_> =
                n.rare.mentions.iter().filter(|x| &x.canonical == canonical).collect();
            let engineering: Vec<_> = n
                .features
                .tokens
                .iter()
                .filter(|t| &t.canonical == canonical && t.kind.is_engineering())
                .collect();
            let df = *n.df.get(canonical).unwrap_or(&0);
            let common = df >= t::common_df_threshold(n.n);
            let (score, spans) = if !engineering.is_empty() {
                (0.96, engineering.iter().map(|t| token_span(t.span)).collect())
            } else if !rare.is_empty() {
                (
                    rare.iter().map(|r| r.surface_score).fold(0., f64::max),
                    rare.iter().map(|t| token_span(t.span)).collect(),
                )
            } else {
                (
                    0.,
                    n.features
                        .tokens
                        .iter()
                        .filter(|t| &t.canonical == canonical)
                        .map(|t| token_span(t.span))
                        .collect(),
                )
            };
            (
                a::TermSideEvidence {
                    surface_score: score,
                    rarity: t::rarity(df, n.n),
                    document_frequency: df,
                    documents: n.n,
                    too_common: common,
                    spans,
                },
                !engineering.is_empty(),
            )
        };
        let (l, le) = side(left);
        let (r, re) = side(right);
        let kind = if l.too_common || r.too_common {
            a::SharedTermKind::Common
        } else if le && re {
            a::SharedTermKind::Engineering
        } else if l.surface_score > 0. && r.surface_score > 0. {
            a::SharedTermKind::Rare
        } else {
            a::SharedTermKind::Ordinary
        };
        terms.push(a::SharedTermEvidence { canonical: canonical.clone(), kind, left: l, right: r });
    }
    // Strong terms are considered first when input exceeds the explicit budget.
    terms.sort_by(|a, b| {
        b.left
            .surface_score
            .min(b.right.surface_score)
            .total_cmp(&a.left.surface_score.min(a.right.surface_score))
            .then(a.canonical.cmp(&b.canonical))
    });
    let truncated = terms.len() > a::MAX_TERM_INPUTS;
    terms.truncate(a::MAX_TERM_INPUTS);
    a::WordEvidenceBatch {
        left_input_revision: left.features.content_fingerprint,
        right_input_revision: right.features.content_fingerprint,
        corpus_epoch: left.rare.df_epoch.max(right.rare.df_epoch),
        terms,
        truncated,
    }
}
pub fn context(l: &Note, r: &Note) -> a::ContextEvidence {
    let overlap = |field: &str| {
        let list = |n: &Note| {
            n.raw[field]
                .as_array()
                .map(|x| {
                    x.iter().filter_map(Value::as_str).map(str::to_owned).collect::<BTreeSet<_>>()
                })
                .unwrap_or_default()
        };
        let a = list(l);
        let b = list(r);
        if a.is_empty() || b.is_empty() {
            None
        } else {
            Some(a.intersection(&b).count() as f64 / a.union(&b).count() as f64)
        }
    };
    a::ContextEvidence {
        writing_time: None,
        engineering_path: None,
        source_session: overlap("source_sessions"),
        user_tag: overlap("user_tags"),
    }
}
pub fn preservation(l: &Note, r: &Note) -> bool {
    let date = |n: &Note| {
        n.raw["updated_at"]
            .as_str()
            .or_else(|| n.raw["created_at"].as_str())
            .unwrap_or("")
            .to_string()
    };
    if date(l) < date(r) {
        a::has_preservation_cue(&r.body)
    } else if date(r) < date(l) {
        a::has_preservation_cue(&l.body)
    } else {
        a::has_preservation_cue(&l.body) || a::has_preservation_cue(&r.body)
    }
}
