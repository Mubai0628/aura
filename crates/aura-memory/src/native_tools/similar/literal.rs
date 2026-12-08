use super::normalized_lines;
use crate::{MemoryResult, MemoryStatus, Vault};
use aura_domain_common::WorkspacePath;
use aura_memory_association_core::text::{TextConfig, TextEngine};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

const WORD_LIMIT: usize = 96;
const MIN_SHARED_WORDS: usize = 4;

pub(crate) fn import_body_hash(body: &str) -> String {
    blake3::hash(normalized_lines(body).trim().as_bytes()).to_hex().to_string()
}

#[derive(Default)]
pub(crate) struct LiteralMatches {
    exact: BTreeSet<String>,
    notes: Vec<BTreeSet<String>>,
    postings: BTreeMap<String, Vec<usize>>,
}

impl LiteralMatches {
    pub(crate) fn from_vault(vault: &Vault) -> MemoryResult<Self> {
        let rows = vault.lock().index.files()?;
        let mut matches = Self::default();
        for (path, hash) in rows {
            let Ok(path) = WorkspacePath::parse(path) else { continue };
            let Some((_, note)) = crate::recall::read_current_document(vault, &path, Some(&hash))?
            else {
                continue;
            };
            let eligible =
                matches!(note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted)
                    && aura_secret_scanner::detect_text(&note.body).is_none();
            if matches.exact.insert(import_body_hash(&note.body)) && eligible {
                matches.index_words(words(&note.title(), &note.body));
            }
        }
        Ok(matches)
    }

    pub(crate) fn compare_and_insert(
        &mut self,
        hash: String,
        title: &str,
        body: &str,
        eligible: bool,
    ) -> (bool, bool) {
        if !self.exact.insert(hash) {
            return (true, true);
        }
        let words = words(title, body);
        let similar = self.is_similar(&words);
        if eligible {
            self.index_words(words);
        }
        (similar, false)
    }

    fn is_similar(&self, words: &BTreeSet<String>) -> bool {
        let mut postings =
            words.iter().filter_map(|word| self.postings.get(word)).collect::<Vec<_>>();
        postings.sort_by_key(|list| list.len());
        let indices = postings.into_iter().take(8).flatten().take(384).collect::<BTreeSet<_>>();
        indices.into_iter().any(|&i| {
            let previous = &self.notes[i];
            let overlap = previous.intersection(words).count();
            let union = previous.len() + words.len() - overlap;
            overlap >= MIN_SHARED_WORDS && overlap * 4 >= union * 3
        })
    }

    fn index_words(&mut self, words: BTreeSet<String>) {
        let index = self.notes.len();
        for word in &words {
            let posting = self.postings.entry(word.clone()).or_default();
            if posting.len() < 384 {
                posting.push(index);
            }
        }
        self.notes.push(words);
    }
}

fn words(title: &str, body: &str) -> BTreeSet<String> {
    static ENGINE: OnceLock<TextEngine> = OnceLock::new();
    let engine = ENGINE.get_or_init(|| {
        TextEngine::bundled(TextConfig::default()).expect("bundled association dictionary")
    });
    let Ok(features) = engine.extract(title, body) else {
        return BTreeSet::new();
    };
    let mut words = BTreeSet::new();
    for token in features.tokens {
        let word = token.canonical;
        if word.len() <= 64 && word.chars().nth(1).is_some() {
            words.insert(word);
        }
        if words.len() == WORD_LIMIT {
            break;
        }
    }
    words
}
