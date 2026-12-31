//! Bounded local matching for Vault notes and conversation sources.
use std::{cmp::Reverse, collections::BTreeSet};
mod synonyms;

pub const QUERY_CHARACTER_LIMIT: usize = 320;
const MAX_TERMS: usize = 32;
const STOP: &[&str] = &[
    "the",
    "please",
    "this",
    "that",
    "these",
    "with",
    "your",
    "what",
    "上一",
    "上次",
    "之前",
    "这些",
    "那个",
    "一下",
    "帮我",
    "请你",
    "继续",
    "之前的",
    "好的",
    "你好",
    "您好",
    "收到",
    "谢谢",
    "嗯嗯",
];

pub struct QueryTerms {
    exact: String,
    words: Vec<String>,
    synonyms: Vec<synonyms::Group>,
}

#[derive(Clone)]
pub struct Passage {
    pub score: u32,
    pub excerpt: String,
}

pub(crate) fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{323af}')
}

pub(crate) fn lower(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut lower = String::with_capacity(text.len());
    lower.extend(text.chars().map(|ch| {
        if ch.is_ascii() || han(ch) {
            ch.to_ascii_lowercase()
        } else {
            ch.to_lowercase().next().unwrap_or(ch)
        }
    }));
    lower
}

impl QueryTerms {
    pub fn new(input: &str) -> Self {
        Self::parse(input, MAX_TERMS)
    }

    fn parse(input: &str, limit: usize) -> Self {
        let exact = lower(&input.trim().chars().take(QUERY_CHARACTER_LIMIT).collect::<String>());
        let mut words = Vec::new();
        let mut seen = BTreeSet::new();
        let mut add = |text: &str| {
            if words.len() < limit
                && text.chars().count() >= 2
                && !STOP.contains(&text)
                && seen.insert(text.to_owned())
            {
                words.push(text.to_owned());
            }
        };
        let runs = exact.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.'));
        for run in runs {
            if run.chars().count() <= 48 {
                add(run);
            }
        }
        for run in exact.split(|c| !han(c)).filter(|run| !run.is_empty()) {
            let chars = run.chars().collect::<Vec<_>>();
            // A two-character Chinese word needs a literal fallback; trigrams use the index.
            for width in [3, 2] {
                for term in chars.windows(width) {
                    add(&term.iter().collect::<String>());
                }
            }
        }
        Self { exact, words, synonyms: Vec::new() }
    }

    pub(crate) fn for_vault(input: &str, with_synonyms: bool) -> Self {
        let mut query = Self::parse(input, usize::MAX);
        if with_synonyms && !query.is_empty() {
            query.synonyms = synonyms::groups_with_limit(&query.exact, usize::MAX);
            for group in &query.synonyms {
                if !query.words.contains(&group.term) {
                    query.words.push(group.term.clone());
                }
            }
        }
        query
    }

    pub(crate) fn select<E>(
        mut self,
        active: u32,
        mut frequency: impl FnMut(&str, &[&str], bool) -> Result<u32, E>,
    ) -> Result<Self, E> {
        let mut present = Vec::new();
        let sole_term = self.words.len() == 1;
        for (index, word) in self.words.iter().enumerate() {
            let aliases = self
                .synonyms
                .iter()
                .find(|group| group.term == *word)
                .map_or(&[][..], |group| group.aliases.as_slice());
            let count = frequency(word, aliases, sole_term)?;
            if count > 0 {
                present.push((index, count));
            }
        }
        present.sort_by_key(|&(_, count)| count);
        if active >= 20 && present.first().is_some_and(|&(_, count)| count * 5 >= active * 4) {
            let rarest = present.iter().copied().min_by_key(|&(index, count)| {
                (count, Reverse(self.words[index].chars().count()), index)
            });
            present.clear();
            present.extend(rarest);
        } else if active >= 20 {
            present.retain(|&(_, count)| count * 5 < active * 4);
        }
        self.words = present
            .into_iter()
            .take(MAX_TERMS)
            .map(|(index, _)| self.words[index].clone())
            .collect();
        self.synonyms.retain(|group| self.words.contains(&group.term));
        if let [word] = self.words.as_slice() {
            self.exact.clone_from(word);
        }
        Ok(self)
    }

    #[must_use]
    pub fn with_synonyms(mut self) -> Self {
        if !self.is_empty() {
            self.synonyms = synonyms::groups(&self.exact);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Frequency selection can leave an isolated word from a much longer request.
    pub fn only_word(&self) -> Option<&str> {
        match self.words.as_slice() {
            [word] => Some(word),
            _ => None,
        }
    }

    /// The bounded tokenizer may drop parts of the original request when a
    /// longer query also includes filenames or earlier turns.
    pub(crate) fn includes_words_of(&self, other: &Self) -> bool {
        other.words.iter().all(|word| self.words.contains(word))
    }

    pub fn match_fraction(&self, name: &str, body: &str) -> f64 {
        let name = lower(name);
        let body = lower(body);
        let matched = self
            .words
            .iter()
            .filter(|word| name.contains(word.as_str()) || body.contains(word.as_str()))
            .count();
        matched as f64 / self.words.len().max(1) as f64
    }

    pub fn fts(&self) -> String {
        self.words
            .iter()
            .map(String::as_str)
            .chain(synonyms::aliases(&self.synonyms))
            .map(fts_word)
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    pub fn passage(&self, name: &str, body: &str, limit: usize) -> Option<Passage> {
        if self.is_empty() {
            return None;
        }
        let title = lower(name);
        let match_body = lower(body);
        let mut score: u32 = 0;
        let mut found = 0;
        let mut best = (0, 0);
        for word in &self.words {
            let title_hit = title.contains(word);
            let body_hit = match_body.find(word);
            if !title_hit && body_hit.is_none() {
                continue;
            }
            found += 1;
            let weight = word.chars().count().min(12) as u32;
            score += weight * if title_hit { 3 } else { 1 };
            if let Some(byte) = body_hit
                && weight > best.0
            {
                best = (weight, byte);
            }
        }
        if found == 0 || (found == 1 && score < 3 && self.words.len() > 1) {
            let (weight, byte) = synonyms::find(&self.synonyms, &self.exact, &title, &match_body)?;
            score = weight;
            best.1 = byte;
        } else if title.contains(&self.exact) || match_body.contains(&self.exact) {
            score += 24;
        }
        let matched = match_body[..best.1].chars().count();
        let start = matched.saturating_sub(limit / 4);
        let excerpt = body.chars().skip(start).take(limit).collect();
        Some(Passage { score, excerpt })
    }

    pub(crate) fn expands_to(&self, seed: &str, alias: &str) -> bool {
        (2..=36).contains(&alias.chars().count())
            && self.passage(seed, "", 0).is_some()
            && self.passage(alias, "", 0).is_none()
    }
}

pub(crate) fn fts_word(word: &str) -> String {
    let escaped = word.replace('"', "\"\"");
    if word.chars().count() == 2 {
        format!("short_terms:\"_{escaped}\"")
    } else {
        format!("{{relative_path title body}}:\"{escaped}\"")
    }
}

pub(crate) fn related_name_pairs(source: &str) -> impl Iterator<Item = (&str, &str)> {
    const MARKERS: [&str; 5] = ["又称", "也称为", "简称", "also known as", "abbreviated as"];
    fn trim(name: &str) -> &str {
        name.trim_matches(|ch: char| ch.is_whitespace() || "：:()（）「」『』\"#“”".contains(ch))
    }
    source.lines().take(12).flat_map(|line| {
        MARKERS.into_iter().filter_map(move |marker| {
            let (left, right) = line.split_once(marker)?;
            Some((
                trim(left.rsplit(['，', '。', '、', ';', '；']).next().unwrap_or(left)),
                trim(right.split(['，', '。', '、', ';', '；']).next().unwrap_or(right)),
            ))
        })
    })
}

/// Expand a search using an explicit same-entity relationship in an authorized source.
/// A source may call the same thing by a formal name and a shorter one, in either order.
pub fn related_names(source: &str, query: &QueryTerms) -> Vec<String> {
    let mut names = Vec::new();
    for (left, right) in related_name_pairs(source) {
        for (seed, alias) in [(left, right), (right, left)] {
            if query.expands_to(seed, alias) && !names.iter().any(|name| name == alias) {
                names.push(alias.to_owned());
                if names.len() == 2 {
                    return names;
                }
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_synsets_match_a_semantic_rename_without_an_explicit_alias() {
        let title = "存档目录";
        let body = "项目要求详见手册。";
        assert!(QueryTerms::new("指南").passage(title, body, 80).is_none());
        let query = QueryTerms::new("指南").with_synonyms();
        let synonym = query.passage(title, body, 80).expect("synonym passage");
        assert!(synonym.excerpt.contains("手册"));
        assert!(query.passage("晚餐", "红烧排骨", 80).is_none());
        let exact = query.passage("直接命中指南", body, 80).expect("exact passage");
        assert!(exact.score > synonym.score);
    }

    #[test]
    fn unquoted_words_may_be_separated_and_reordered() {
        let query = QueryTerms::new("工作区 参考文献");
        let body = format!("{}参考文献在本工作区索引。", "略".repeat(500));
        let hit = query.passage("项目笔记", &body, 80).expect("passage matching both terms");
        assert!(hit.excerpt.contains("参考文献"));
        assert!(query.passage("与此无关", "你好", 80).is_none());
    }

    #[test]
    fn matching_sources_can_supply_an_alternate_name() {
        assert_eq!(
            related_names("排版规约又称交付外观。", &QueryTerms::new("排版规约")),
            vec!["交付外观"]
        );
        assert!(related_names("排版规约比较复杂。", &QueryTerms::new("排版规约")).is_empty());
    }
}
