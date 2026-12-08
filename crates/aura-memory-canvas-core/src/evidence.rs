use crate::NoteKey;
use aura_memory_association_core::{
    FrozenConfig,
    association::{self as score, SharedTermKind, TermSideEvidence, Utf8Span, WordEvidenceBatch},
    text::{self, TextConfig, TextEngine},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

#[derive(Clone, Debug, PartialEq)]
pub struct LexicalEvidence {
    terms: BTreeMap<String, Term>,
    pub truncated: bool,
    pub primary_targets: Vec<score::TypedTarget>,
    pub preservation_cue: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Term {
    engineering: Vec<Utf8Span>,
    ordinary: Vec<Utf8Span>,
    rare: Vec<(f64, Utf8Span)>,
}

impl LexicalEvidence {
    pub fn extract(title: &str, body: &str) -> Option<Self> {
        static ENGINE: OnceLock<TextEngine> = OnceLock::new();
        let engine = ENGINE.get_or_init(|| {
            TextEngine::bundled(TextConfig::default()).expect("bundled association dictionary")
        });
        let evidence = engine.extract(title, body).ok()?;
        let mut terms = BTreeMap::<String, Term>::new();
        let mut targets = BTreeSet::new();
        for token in evidence.tokens {
            if let Some(target) = primary_target(&token, body) {
                targets.insert(target);
            }
            let item = terms.entry(token.canonical).or_default();
            let spans = if token.kind.is_engineering() {
                &mut item.engineering
            } else {
                &mut item.ordinary
            };
            if spans.len() < 8 {
                spans.push(span(token.span));
            }
        }
        for seed in evidence.rare_seeds {
            let item = terms.entry(seed.canonical).or_default();
            if item.rare.len() < 8 {
                item.rare.push((seed.surface_score, span(seed.span)));
            }
        }
        Some(Self {
            terms,
            truncated: evidence.truncated,
            primary_targets: targets.into_iter().collect(),
            preservation_cue: score::has_preservation_cue(body),
        })
    }

    pub fn lexical_overlap(&self, other: &Self) -> f64 {
        let denominator = self.terms.len().min(other.terms.len());
        if denominator == 0 {
            return 0.0;
        }
        self.terms.keys().filter(|key| other.terms.contains_key(*key)).count() as f64
            / denominator as f64
    }

    pub fn label_terms(&self) -> Vec<String> {
        self.terms.keys().filter(|word| (2..=80).contains(&word.len())).take(128).cloned().collect()
    }

    pub fn candidate_keys(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let engineering = self
            .terms
            .iter()
            .filter(|(_, t)| !t.engineering.is_empty())
            .take(28)
            .map(|(key, _)| key.clone())
            .collect();
        let all = self.terms.keys().take(512).cloned().collect();
        (engineering, all)
    }
}

fn primary_target(token: &text::Token, body: &str) -> Option<score::TypedTarget> {
    use score::TargetKind as Kind;
    let kind = match token.kind {
        text::TokenKind::Path => Kind::FilePath,
        text::TokenKind::CodeSymbol => Kind::QualifiedSymbol,
        text::TokenKind::Url => Kind::Url,
        text::TokenKind::Email => Kind::Email,
        text::TokenKind::Issue => Kind::Ticket,
        _ => return None,
    };
    let primary = token.span.field == text::TextField::Title
        || body.get(..token.span.start).is_some_and(|before| before.ends_with('`'))
            && body.get(token.span.end..).is_some_and(|after| after.starts_with('`'));
    primary.then(|| score::TypedTarget {
        kind,
        namespace: "note-primary-engineering".into(),
        value: token.surface.clone(),
        primary,
    })
}

fn span(value: text::Utf8Span) -> Utf8Span {
    Utf8Span {
        field: match value.field {
            text::TextField::Title => score::TextField::Title,
            text::TextField::Body => score::TextField::Body,
        },
        start: value.start,
        end: value.end,
    }
}

#[derive(Default)]
pub(crate) struct Corpus {
    postings: BTreeMap<String, BTreeSet<NoteKey>>,
    documents: BTreeMap<String, usize>,
    frequencies: BTreeMap<String, BTreeMap<String, usize>>,
    epoch: u64,
    /// Document count each Vault's current DF epoch scores against.
    epoch_documents: BTreeMap<String, usize>,
}

impl Corpus {
    pub fn count(&self, vault: &str) -> usize {
        self.documents.get(vault).copied().unwrap_or_default()
    }

    pub fn epoch_count(&self, vault: &str) -> usize {
        self.epoch_documents.get(vault).copied().unwrap_or_else(|| self.count(vault))
    }

    /// A new epoch is needed only when the common-word threshold moves. Between epochs
    /// rarity uses the epoch's document count, so one more note does not rescore the Vault.
    pub fn epoch_is_stale(&self, vault: &str) -> bool {
        text::common_df_threshold(self.count(vault))
            != text::common_df_threshold(self.epoch_count(vault))
    }

    pub fn advance_epoch(&mut self, vault: &str) {
        self.epoch += 1;
        self.epoch_documents.insert(vault.to_owned(), self.count(vault));
    }

    pub fn update(
        &mut self,
        note: &NoteKey,
        previous: Option<&LexicalEvidence>,
        next: Option<&LexicalEvidence>,
    ) -> Vec<String> {
        let before = self.count(&note.vault);
        self.epoch_documents.entry(note.vault.clone()).or_insert(before);
        // A word that stays too common contributes no evidence, so its users need no rescoring.
        let common = text::common_df_threshold(self.epoch_count(&note.vault));
        let size = self.documents.entry(note.vault.clone()).or_default();
        *size += usize::from(next.is_some());
        *size -= usize::from(previous.is_some());
        let counts = self.frequencies.entry(note.vault.clone()).or_default();
        let mut changed = Vec::new();
        if let Some(old) = previous {
            for key in
                old.terms.keys().filter(|key| !next.is_some_and(|x| x.terms.contains_key(*key)))
            {
                if let Some(notes) = self.postings.get_mut(key) {
                    notes.remove(note);
                    if notes.is_empty() {
                        self.postings.remove(key);
                    }
                }
                if let Some(count) = counts.get_mut(key) {
                    *count -= 1;
                    if *count < common {
                        changed.push(key.clone());
                    }
                    if *count == 0 {
                        counts.remove(key);
                    }
                }
            }
        }
        if let Some(new) = next {
            for key in
                new.terms.keys().filter(|key| !previous.is_some_and(|x| x.terms.contains_key(*key)))
            {
                self.postings.entry(key.clone()).or_default().insert(note.clone());
                let count = counts.entry(key.clone()).or_default();
                if *count < common {
                    changed.push(key.clone());
                }
                *count += 1;
            }
        }
        changed
    }

    pub fn affected(&self, key: &str) -> Option<&BTreeSet<NoteKey>> {
        self.postings.get(key)
    }

    pub fn evidence(
        &self,
        left: (&NoteKey, &LexicalEvidence),
        right: (&NoteKey, &LexicalEvidence),
        revisions: [u64; 2],
        allow_rare: bool,
    ) -> WordEvidenceBatch {
        let ((left_key, left), (right_key, right)) = (left, right);
        let mut terms = Vec::new();
        let (small, large) = if left.terms.len() <= right.terms.len() {
            (&left.terms, &right.terms)
        } else {
            (&right.terms, &left.terms)
        };
        for key in small.keys().filter(|key| large.contains_key(*key)) {
            let left = &left.terms[key];
            let right = &right.terms[key];
            let side = |entry: &NoteKey, term: &Term| {
                // The epoch keeps the common threshold equal for both counts; rarity
                // uses the epoch's count so other notes need no rescoring in between.
                let n = self.count(&entry.vault);
                let df = self
                    .frequencies
                    .get(&entry.vault)
                    .and_then(|terms| terms.get(key))
                    .copied()
                    .unwrap_or_default();
                let rarity = text::rarity(df, self.epoch_count(&entry.vault));
                let common = df >= text::common_df_threshold(n);
                let (surface_score, spans) = if !term.engineering.is_empty() {
                    (0.96, term.engineering.clone())
                } else {
                    let seeds = term
                        .rare
                        .iter()
                        .filter(|(score, _)| {
                            score * (0.8 + 0.2 * rarity) >= FrozenConfig::embedded().rare_minimum
                        })
                        .collect::<Vec<_>>();
                    if seeds.is_empty() || !allow_rare {
                        (0.0, term.ordinary.clone())
                    } else {
                        (
                            seeds.iter().map(|(s, _)| *s).fold(0.0, f64::max),
                            seeds.iter().map(|(_, span)| *span).collect(),
                        )
                    }
                };
                TermSideEvidence {
                    surface_score,
                    rarity,
                    document_frequency: df,
                    documents: n,
                    too_common: common,
                    spans,
                }
            };
            let (l, r) = (side(left_key, left), side(right_key, right));
            let kind = if l.too_common || r.too_common {
                SharedTermKind::Common
            } else if !left.engineering.is_empty() && !right.engineering.is_empty() {
                SharedTermKind::Engineering
            } else if allow_rare && l.surface_score > 0.0 && r.surface_score > 0.0 {
                SharedTermKind::Rare
            } else {
                SharedTermKind::Ordinary
            };
            terms.push(score::SharedTermEvidence {
                canonical: key.clone(),
                kind,
                left: l,
                right: r,
            });
        }
        terms.sort_by(|a, b| {
            b.left
                .surface_score
                .min(b.right.surface_score)
                .total_cmp(&a.left.surface_score.min(a.right.surface_score))
                .then(a.canonical.cmp(&b.canonical))
        });
        let truncated = terms.len() > score::MAX_TERM_INPUTS || left.truncated || right.truncated;
        terms.truncate(score::MAX_TERM_INPUTS);
        WordEvidenceBatch {
            left_input_revision: revisions[0],
            right_input_revision: revisions[1],
            corpus_epoch: self.epoch,
            terms,
            truncated,
        }
    }
}
