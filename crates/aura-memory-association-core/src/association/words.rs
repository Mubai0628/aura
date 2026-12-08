use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedTermKind {
    Rare,
    Engineering,
    Ordinary,
    Common,
}

#[derive(Debug, Clone)]
pub struct TermSideEvidence {
    /// Use A1.surface_score, NOT A1.score (which already includes rarity).
    pub surface_score: f64,
    pub rarity: f64,
    pub document_frequency: usize,
    pub documents: usize,
    pub too_common: bool,
    pub spans: Vec<Utf8Span>,
}

#[derive(Debug, Clone)]
pub struct SharedTermEvidence {
    pub canonical: String,
    pub kind: SharedTermKind,
    pub left: TermSideEvidence,
    pub right: TermSideEvidence,
}

#[derive(Debug, Clone)]
pub struct WordEvidenceBatch {
    pub left_input_revision: u64,
    pub right_input_revision: u64,
    /// Adapter-owned pair/view DF snapshot revision; not global other-project DF.
    pub corpus_epoch: u64,
    pub terms: Vec<SharedTermEvidence>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct WordConfig {
    pub max_terms_visited: usize,
    pub max_independent_terms: usize,
    pub max_spans_per_side: usize,
    pub minimum_surface_score: f64,
    pub rarity_floor_multiplier: f64,
}

impl Default for WordConfig {
    fn default() -> Self {
        Self {
            max_terms_visited: 128,
            max_independent_terms: 4,
            max_spans_per_side: 8,
            minimum_surface_score: 0.6,
            rarity_floor_multiplier: 0.8,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordContribution {
    pub canonical: String,
    pub strength: f64,
    pub kind: SharedTermKind,
    pub left_df: usize,
    pub right_df: usize,
    pub left_documents: usize,
    pub right_documents: usize,
    pub left_spans: Vec<Utf8Span>,
    pub right_spans: Vec<Utf8Span>,
}

#[derive(Debug, Clone)]
pub struct WordScore {
    pub left_input_revision: u64,
    pub right_input_revision: u64,
    pub corpus_epoch: u64,
    pub strength: f64,
    pub independent_terms: Vec<WordContribution>,
    pub common_terms: Vec<String>,
    pub visited_terms: usize,
    pub omitted_correlated_terms: usize,
    pub truncated: bool,
    pub small_corpus: bool,
}

/// Matches A0/A1's initial statistic. Lexical generic/stop words are separately
/// marked Common, regardless of this threshold. It is not a trained classifier.
pub fn common_df_threshold(documents: usize) -> usize {
    ((2.0 * (documents as f64).sqrt()).ceil() as usize).max(3)
}

pub fn score_shared_words(
    batch: &WordEvidenceBatch,
    config: &WordConfig,
) -> Result<WordScore, ScoreError> {
    if config.max_terms_visited == 0
        || config.max_terms_visited > MAX_TERM_INPUTS
        || config.max_independent_terms == 0
        || config.max_independent_terms > 8
        || config.max_spans_per_side == 0
        || config.max_spans_per_side > 16
        || !unit(config.minimum_surface_score)
        || !unit(config.rarity_floor_multiplier)
    {
        return Err(ScoreError::InvalidConfig);
    }
    let mut usable = Vec::new();
    let mut common = BTreeSet::new();
    let mut small = false;
    let visited = batch.terms.len().min(config.max_terms_visited);
    let mut truncated = batch.truncated || visited < batch.terms.len();
    for term in batch.terms.iter().take(visited) {
        if term.canonical.is_empty() || term.canonical.len() > 1024 {
            return Err(ScoreError::InvalidWordEvidence);
        }
        let mut spans = Vec::new();
        for side in [&term.left, &term.right] {
            if !unit(side.surface_score)
                || !unit(side.rarity)
                || side.documents == 0
                || side.document_frequency == 0
                || side.document_frequency > side.documents
            {
                return Err(ScoreError::InvalidWordEvidence);
            }
            small |= side.documents < 32;
            let selected: Vec<_> =
                side.spans.iter().take(config.max_spans_per_side).copied().collect();
            if selected.iter().any(|s| !s.valid()) {
                return Err(ScoreError::InvalidWordEvidence);
            }
            truncated |= side.spans.len() > config.max_spans_per_side;
            spans.push(selected);
        }
        let is_common = term.kind == SharedTermKind::Common
            || term.left.too_common
            || term.right.too_common
            || term.left.document_frequency >= common_df_threshold(term.left.documents)
            || term.right.document_frequency >= common_df_threshold(term.right.documents);
        if is_common {
            common.insert(term.canonical.clone());
            continue;
        }
        // A1's high precision candidates and engineering rules can supply word
        // anchors. Ordinary words stay explanations/candidates, not hidden NER.
        if term.kind == SharedTermKind::Ordinary {
            continue;
        }
        let surface = term.left.surface_score.min(term.right.surface_score);
        if surface < config.minimum_surface_score || spans[0].is_empty() || spans[1].is_empty() {
            continue;
        }
        let rarity = term.left.rarity.min(term.right.rarity);
        let strength = surface
            * (config.rarity_floor_multiplier + (1.0 - config.rarity_floor_multiplier) * rarity);
        usable.push(WordContribution {
            canonical: term.canonical.clone(),
            strength,
            kind: term.kind,
            left_df: term.left.document_frequency,
            right_df: term.right.document_frequency,
            left_documents: term.left.documents,
            right_documents: term.right.documents,
            left_spans: spans.remove(0),
            right_spans: spans.remove(0),
        });
    }
    usable.sort_by(|a, b| b.strength.total_cmp(&a.strength).then(a.canonical.cmp(&b.canonical)));
    let mut selected: Vec<WordContribution> = Vec::new();
    let mut correlated = 0;
    for item in usable {
        if selected.iter().any(|old| {
            old.canonical == item.canonical
                || spans_overlap(&old.left_spans, &item.left_spans)
                || spans_overlap(&old.right_spans, &item.right_spans)
        }) {
            correlated += 1;
            continue;
        }
        if selected.len() < config.max_independent_terms {
            selected.push(item);
        }
    }
    let strength = 1.0 - selected.iter().map(|t| 1.0 - t.strength).product::<f64>();
    Ok(WordScore {
        left_input_revision: batch.left_input_revision,
        right_input_revision: batch.right_input_revision,
        corpus_epoch: batch.corpus_epoch,
        strength,
        independent_terms: selected,
        common_terms: common.into_iter().collect(),
        visited_terms: visited,
        omitted_correlated_terms: correlated,
        truncated,
        small_corpus: small,
    })
}

fn spans_overlap(left: &[Utf8Span], right: &[Utf8Span]) -> bool {
    left.iter().any(|a| right.iter().any(|b| a.overlaps(b)))
}
