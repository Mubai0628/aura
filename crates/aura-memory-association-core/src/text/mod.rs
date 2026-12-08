//! Text extraction, source spans and per-Vault document frequencies.
use std::collections::BTreeSet;

mod dictionary;
mod extract;
mod markdown;
mod rare;

pub use extract::{TextEngine, normalize_surface};
pub use markdown::strip_managed_wikilink_lines;
pub use rare::*;

#[cfg(test)]
mod tests;

pub const TEXT_ALGORITHM_VERSION: u64 = 2;
pub const DICTIONARY_SHA256: &str =
    "7197c3211ddd98962b036cdf40324d1ea2bfaa12bd028e68faa70111a88e12a8";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextField {
    Title,
    Body,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf8Span {
    pub field: TextField,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermOrigin {
    AuraRule,
    AuraStatistic,
    Plugin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TokenKind {
    ChineseWord,
    EnglishWord,
    CodeSymbol,
    Path,
    Url,
    Email,
    Handle,
    Issue,
    Serial,
}
impl TokenKind {
    pub fn is_engineering(self) -> bool {
        !matches!(self, Self::ChineseWord | Self::EnglishWord)
    }
}
#[derive(Clone, Debug)]
pub struct Token {
    pub canonical: String,
    pub surface: String,
    pub span: Utf8Span,
    pub kind: TokenKind,
    pub origin: TermOrigin,
    /// A local rule hint, NOT a globally resolved object identity.
    pub namespace_hint: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RareKind {
    Person,
    Group,
    Service,
    Project,
    Product,
    ProperWord,
}
#[derive(Clone, Debug)]
pub struct RareSeed {
    pub canonical: String,
    pub surface: String,
    pub span: Utf8Span,
    pub surface_score: f64,
    pub type_guess: Option<RareKind>,
    pub origin: TermOrigin,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct TextFeatures {
    pub tokens: Vec<Token>,
    pub rare_seeds: Vec<RareSeed>,
    pub excluded_ranges: Vec<Utf8Span>,
    pub content_fingerprint: u64,
    pub profile_id: u64,
    pub truncated: bool,
}
impl TextFeatures {
    /// Each canonical term counts once per document, including composed rare
    /// seeds. No adjacent-character ngrams are inserted as independent words.
    pub fn unique_terms(&self) -> BTreeSet<String> {
        self.tokens
            .iter()
            .map(|t| t.canonical.clone())
            .chain(self.rare_seeds.iter().map(|t| t.canonical.clone()))
            .collect()
    }
}
#[derive(Clone, Debug)]
pub struct TextConfig {
    pub max_input_bytes: usize,
    pub max_tokens: usize,
    pub max_term_bytes: usize,
}
impl Default for TextConfig {
    fn default() -> Self {
        Self { max_input_bytes: 1_048_576, max_tokens: 16_384, max_term_bytes: 512 }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextError {
    InputTooLarge,
    InvalidConfig,
    InvalidDictionary,
    ProfileMismatch,
}
