use crate::{MemoryDocument, UNTITLED_MEMORY_TITLE};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;

const HEADING_LIMIT: usize = 200;
const SENTENCE_LIMIT: usize = 40;

#[derive(Clone, Copy)]
enum Block {
    Prose,
    Heading { primary: bool },
    Ignored,
}

pub(crate) fn title(note: &MemoryDocument) -> String {
    if let Some(heading) = simple_opening_heading(&note.body) {
        return heading;
    }
    let body = without_property_and_related_lines(&note.body);
    let options = Options::ENABLE_WIKILINKS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut block = Block::Prose;
    let mut text = Text::default();
    let mut links = 0usize;
    let mut first_heading = None;
    let mut first_prose = None;
    for (event, range) in Parser::new_ext(&body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                finish_prose(&mut text, &mut first_prose);
                block = Block::Heading {
                    primary: level == HeadingLevel::H1
                        && body[range.start..].trim_start().starts_with("# "),
                };
            }
            Event::End(TagEnd::Heading(_)) => {
                let label = text.value.trim();
                if !label.is_empty() {
                    if matches!(block, Block::Heading { primary: true }) {
                        return label.to_owned();
                    }
                    first_heading.get_or_insert_with(|| label.to_owned());
                }
                text = Text::default();
                block = Block::Prose;
            }
            Event::Start(Tag::CodeBlock(_) | Tag::MetadataBlock(_)) => {
                finish_prose(&mut text, &mut first_prose);
                block = Block::Ignored;
            }
            Event::End(TagEnd::CodeBlock | TagEnd::MetadataBlock(_)) => block = Block::Prose,
            Event::Start(Tag::Paragraph | Tag::Item)
            | Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                finish_prose(&mut text, &mut first_prose);
            }
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => links += 1,
            Event::End(TagEnd::Link | TagEnd::Image) => links -= 1,
            Event::Text(value) | Event::Code(value) => {
                let limit = match block {
                    Block::Heading { .. } => HEADING_LIMIT,
                    Block::Prose if first_prose.is_none() => SENTENCE_LIMIT + 1,
                    _ => continue,
                };
                text.push(&value, limit, links == 0);
            }
            Event::SoftBreak | Event::HardBreak
                if matches!(block, Block::Prose) && first_prose.is_none() =>
            {
                text.push(" ", SENTENCE_LIMIT + 1, false);
            }
            _ => {}
        }
    }
    finish_prose(&mut text, &mut first_prose);
    note.imported_title()
        .filter(|title| !title.trim().is_empty())
        .map(|title| title.trim().chars().take(HEADING_LIMIT).collect())
        .or(first_heading)
        .or(first_prose)
        .unwrap_or_else(|| UNTITLED_MEMORY_TITLE.into())
}

fn simple_opening_heading(body: &str) -> Option<String> {
    let first = body.lines().find(|line| !line.trim().is_empty())?;
    let heading = first.strip_prefix("# ")?.trim();
    if heading.is_empty() || heading.contains(['[', '`', '*', '_', '<', '&', '#', '\\', '~']) {
        return None;
    }
    Some(heading.chars().take(HEADING_LIMIT).collect())
}

fn without_property_and_related_lines(body: &str) -> Cow<'_, str> {
    fn skip(line: &str) -> bool {
        let line = line.trim();
        if line
            .strip_prefix("相关：")
            .or_else(|| line.strip_prefix("相关:"))
            .is_some_and(|rest| rest.trim_start().starts_with("[["))
        {
            return true;
        }
        // An inline Obsidian property has a field name followed by :: and a value.
        line.split_once("::").is_some_and(|(key, value)| {
            !key.is_empty()
                && key.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
                && (value.is_empty() || value.starts_with(char::is_whitespace))
        })
    }
    if !body.lines().any(skip) {
        return Cow::Borrowed(body);
    }
    Cow::Owned(
        body.split_inclusive('\n').map(|line| if skip(line) { "\n" } else { line }).collect(),
    )
}

#[derive(Default)]
struct Text {
    value: String,
    characters: usize,
    has_words_outside_links: bool,
}

impl Text {
    fn push(&mut self, fragment: &str, limit: usize, outside_link: bool) {
        self.has_words_outside_links |= outside_link
            && fragment.split_whitespace().any(|word| {
                !word.starts_with("https://")
                    && !word.starts_with("http://")
                    && word.chars().any(char::is_alphanumeric)
            });
        for ch in fragment.chars() {
            if self.characters == limit {
                break;
            }
            if ch.is_whitespace() {
                if self.value.is_empty() || self.value.ends_with(' ') {
                    continue;
                }
                self.value.push(' ');
            } else if !ch.is_control() {
                self.value.push(ch);
            } else {
                continue;
            }
            self.characters += 1;
        }
    }
}

fn finish_prose(text: &mut Text, first: &mut Option<String>) {
    let text = std::mem::take(text);
    if first.is_none() && text.has_words_outside_links {
        let end = text.value.char_indices().find_map(|(index, ch)| {
            let after = index + ch.len_utf8();
            let stop = match ch {
                '。' | '！' | '？' | '!' | '?' | '…' => true,
                '.' => text.value[after..]
                    .chars()
                    .next()
                    .is_none_or(|next| !next.is_ascii_alphanumeric()),
                _ => false,
            };
            // A label carries no full stop; a question or an exclamation keeps its mark.
            stop.then_some(if matches!(ch, '。' | '.') { index } else { after })
        });
        let sentence: String =
            text.value[..end.unwrap_or(text.value.len())].chars().take(SENTENCE_LIMIT).collect();
        if !sentence.trim_end().is_empty() {
            *first = Some(sentence.trim_end().to_owned());
        }
    }
}
