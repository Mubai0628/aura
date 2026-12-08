use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct DfDelta {
    pub epoch: u64,
    pub changed_terms: Vec<String>,
    pub documents_changed: bool,
    pub document_count_changed: bool,
    pub common_threshold_before: usize,
    pub common_threshold_after: usize,
}
#[derive(Clone, Debug)]
pub struct VaultDf {
    pub vault_id: u64,
    epoch: u64,
    profile_id: Option<u64>,
    documents: BTreeMap<u64, BTreeSet<String>>,
    frequencies: BTreeMap<String, usize>,
}
impl VaultDf {
    pub fn new(vault_id: u64) -> Self {
        Self {
            vault_id,
            epoch: 0,
            profile_id: None,
            documents: BTreeMap::new(),
            frequencies: BTreeMap::new(),
        }
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn document_count(&self) -> usize {
        self.documents.len()
    }
    pub fn frequency(&self, term: &str) -> usize {
        self.frequencies.get(term).copied().unwrap_or(0)
    }
    pub fn term_count(&self) -> usize {
        self.frequencies.len()
    }
    pub fn upsert(&mut self, note_id: u64, features: &TextFeatures) -> Result<DfDelta, TextError> {
        if self.profile_id.is_some_and(|p| p != features.profile_id) {
            return Err(TextError::ProfileMismatch);
        }
        self.profile_id = Some(features.profile_id);
        let current = features.unique_terms();
        let threshold_before = common_df_threshold(self.document_count());
        let is_new = !self.documents.contains_key(&note_id);
        if self.documents.get(&note_id) == Some(&current) {
            return Ok(DfDelta {
                epoch: self.epoch,
                changed_terms: vec![],
                documents_changed: false,
                document_count_changed: false,
                common_threshold_before: threshold_before,
                common_threshold_after: threshold_before,
            });
        }
        let old = self.documents.remove(&note_id).unwrap_or_default();
        let mut changed = BTreeSet::new();
        for t in old.difference(&current) {
            let f = self.frequencies.get_mut(t).expect("term indexed in previous revision");
            *f -= 1;
            if *f == 0 {
                self.frequencies.remove(t);
            }
            changed.insert(t.clone());
        }
        for t in current.difference(&old) {
            *self.frequencies.entry(t.clone()).or_default() += 1;
            changed.insert(t.clone());
        }
        self.documents.insert(note_id, current);
        self.epoch = self.epoch.wrapping_add(1);
        Ok(DfDelta {
            epoch: self.epoch,
            changed_terms: changed.into_iter().collect(),
            documents_changed: true,
            document_count_changed: is_new,
            common_threshold_before: threshold_before,
            common_threshold_after: common_df_threshold(self.document_count()),
        })
    }
    pub fn remove(&mut self, note_id: u64) -> DfDelta {
        let threshold_before = common_df_threshold(self.document_count());
        let Some(old) = self.documents.remove(&note_id) else {
            return DfDelta {
                epoch: self.epoch,
                changed_terms: vec![],
                documents_changed: false,
                document_count_changed: false,
                common_threshold_before: threshold_before,
                common_threshold_after: threshold_before,
            };
        };
        for t in &old {
            let f = self.frequencies.get_mut(t).expect("term indexed in previous revision");
            *f -= 1;
            if *f == 0 {
                self.frequencies.remove(t);
            }
        }
        self.epoch = self.epoch.wrapping_add(1);
        DfDelta {
            epoch: self.epoch,
            changed_terms: old.into_iter().collect(),
            documents_changed: true,
            document_count_changed: true,
            common_threshold_before: threshold_before,
            common_threshold_after: common_df_threshold(self.document_count()),
        }
    }
    pub fn snapshot(&self) -> DfSnapshot {
        DfSnapshot {
            vault_id: self.vault_id,
            epoch: self.epoch,
            documents: self.document_count(),
            frequencies: self.frequencies.clone(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct DfSnapshot {
    pub vault_id: u64,
    pub epoch: u64,
    pub documents: usize,
    pub frequencies: BTreeMap<String, usize>,
}
pub fn common_df_threshold(documents: usize) -> usize {
    3usize.max((2.0 * (documents as f64).sqrt()).ceil() as usize)
}
pub fn rarity(df: usize, documents: usize) -> f64 {
    let n = documents.max(32) as f64;
    (((n + 1.0) / ((df as f64) + 1.0)).ln() / (n + 1.0).ln()).clamp(0.0, 1.0)
}
#[derive(Clone, Debug)]
pub struct RarityConfig {
    pub minimum_score: f64,
    pub maximum_mentions: usize,
}
impl Default for RarityConfig {
    fn default() -> Self {
        Self { minimum_score: 0.80, maximum_mentions: 128 }
    }
}
#[derive(Clone, Debug)]
pub struct RareMention {
    pub canonical: String,
    pub surface: String,
    pub span: Utf8Span,
    pub score: f64,
    pub surface_score: f64,
    pub rarity: f64,
    pub df: usize,
    pub documents: usize,
    pub origin: TermOrigin,
    pub type_guess: Option<RareKind>,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct CommonTerm {
    pub canonical: String,
    pub df: usize,
    pub documents: usize,
    pub threshold: usize,
}
#[derive(Clone, Debug)]
pub struct RareOutput {
    pub vault_id: u64,
    pub df_epoch: u64,
    pub mentions: Vec<RareMention>,
    pub common_terms: Vec<CommonTerm>,
    pub small_corpus: bool,
    pub truncated: bool,
}
pub fn identify_rare(
    features: &TextFeatures,
    stats: &VaultDf,
    cfg: &RarityConfig,
) -> Result<RareOutput, TextError> {
    if !cfg.minimum_score.is_finite()
        || !(0.0..=1.0).contains(&cfg.minimum_score)
        || cfg.maximum_mentions == 0
    {
        return Err(TextError::InvalidConfig);
    }
    if stats.profile_id.is_some_and(|p| p != features.profile_id) {
        return Err(TextError::ProfileMismatch);
    }
    let n = stats.document_count();
    let threshold = common_df_threshold(n);
    let mut output = RareOutput {
        vault_id: stats.vault_id,
        df_epoch: stats.epoch,
        mentions: vec![],
        common_terms: vec![],
        small_corpus: n < 32,
        truncated: features.truncated,
    };
    for t in features.unique_terms() {
        let df = stats.frequency(&t);
        if df >= threshold {
            output.common_terms.push(CommonTerm { canonical: t, df, documents: n, threshold });
        }
    }
    for seed in &features.rare_seeds {
        let df = stats.frequency(&seed.canonical);
        if df >= threshold {
            continue;
        }
        let r = rarity(df, n);
        let score = seed.surface_score * (0.8 + 0.2 * r);
        if score < cfg.minimum_score {
            continue;
        }
        if output.mentions.len() >= cfg.maximum_mentions {
            output.truncated = true;
            break;
        }
        let mut reasons = seed.reasons.clone();
        reasons.push(format!("Vault DF {df}/{n}; fixed rule score, not calibrated probability"));
        output.mentions.push(RareMention {
            canonical: seed.canonical.clone(),
            surface: seed.surface.clone(),
            span: seed.span,
            score,
            surface_score: seed.surface_score,
            rarity: r,
            df,
            documents: n,
            origin: TermOrigin::AuraStatistic,
            type_guess: seed.type_guess,
            reasons,
        });
    }
    Ok(output)
}
