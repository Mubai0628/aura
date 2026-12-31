//! Only verified values from the specified field can be direct search evidence.
use super::*;
use MemorySearchField as Field;
use std::collections::BTreeSet;

pub(super) fn validate(input: &MemorySearchInput) -> MemoryResult<()> {
    if !(1..=10).contains(&input.queries.len()) {
        return Err(MemoryError::Invalid("memory search needs 1 to 10 queries"));
    }
    for q in &input.queries {
        validate_condition(&q.fields, &q.query)?;
        if let Some(subject) = &q.subject {
            validate_condition(&subject.fields, &subject.query)?;
        }
        if structural_only(&q.fields, &q.query)
            && q.subject.as_ref().is_none_or(|s| structural_only(&s.fields, &s.query))
        {
            return Err(MemoryError::Invalid(
                "use a specific term or subject, not just Markdown markers or a file extension",
            ));
        }
        if q.category.as_ref().is_some_and(|c| c.trim().is_empty() || c.len() > 64) {
            return Err(MemoryError::Invalid("invalid search category"));
        }
        if !(1..=100).contains(&q.hit_limit()) {
            return Err(MemoryError::Invalid("search limit must be 1 to 100"));
        }
    }
    Ok(())
}

fn validate_condition(selected: &[Field], query: &str) -> MemoryResult<()> {
    let text = query.trim();
    if text.is_empty() || text.contains('\0') || query.chars().count() > 256 {
        return Err(MemoryError::Invalid("query needs 1 to 256 nonblank characters"));
    }
    let fields = selected.iter().collect::<BTreeSet<_>>();
    if fields.is_empty() || fields.len() != selected.len() {
        return Err(MemoryError::Invalid("choose one or more distinct search fields"));
    }
    if selected
        .iter()
        .any(|f| matches!(f, Field::CreatedAt | Field::UpdatedAt | Field::LastConfirmedAt))
        && !valid_utc_date(text)
    {
        return Err(MemoryError::Invalid("date needs UTC YYYY, YYYY-MM or YYYY-MM-DD"));
    }
    Ok(())
}

// This applies per lookup, never across independent queries. Exact labels and dates
// remain available. Keep ordinary words, short identifiers, emoji and names like C#.
fn structural_only(fields: &[Field], text: &str) -> bool {
    fields.iter().any(|f| matches!(f, Field::Body | Field::Title | Field::Filename))
        && text.split_whitespace().all(|term| {
            let suffix = term.trim_start_matches('*');
            term.chars().all(|c| "#*_`~-+=>.[]()!|".contains(c))
                || suffix.eq_ignore_ascii_case(".md")
                || suffix.eq_ignore_ascii_case(".markdown")
        })
}

fn valid_utc_date(value: &str) -> bool {
    let day = match value.len() {
        4 => format!("{value}-01-01"),
        7 => format!("{value}-01"),
        10 => value.to_owned(),
        _ => return false,
    };
    if !day
        .bytes()
        .enumerate()
        .all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() })
    {
        return false;
    }
    format!("{day}T00:00:00Z").parse::<aura_domain_common::UtcTimestamp>().is_ok()
}

pub(super) fn matches(
    selected: &[Field],
    query: &str,
    path: &str,
    note: &MemoryDocument,
) -> Vec<MemoryFieldMatch> {
    let text = query.trim();
    let metadata = &note.metadata;
    let date = |value: aura_domain_common::UtcTimestamp, key: &str| {
        let time = value.to_string();
        (time.starts_with(text) && !metadata.unknown_fields().iter().any(|name| name == key))
            .then_some(time)
    };
    selected
        .iter()
        .filter_map(|&field| {
            let evidence = match field {
                Field::Body => excerpt(&note.body, text),
                Field::Title => excerpt(&note.title(), text),
                Field::Filename => {
                    let name = path.rsplit('/').next()?;
                    matches_memory_filename(name, text).then(|| name.to_owned())
                }
                Field::Tag => metadata.tags.iter().find(|v| v.as_str() == text).cloned(),
                Field::CreatedAt => date(metadata.created_at, "created_at"),
                Field::UpdatedAt => date(metadata.updated_at, "updated_at"),
                Field::LastConfirmedAt => date(metadata.last_confirmed_at?, "last_confirmed_at"),
            }?;
            Some(MemoryFieldMatch { field, evidence })
        })
        .collect()
}

// Keep excerpts near the actual literal matches, including terms far apart in long documents.
// Unicode lowercasing can change byte lengths, so never slice the original with folded offsets.
fn excerpt(value: &str, query: &str) -> Option<String> {
    let folded = value.to_lowercase();
    let query = query.to_lowercase();
    let mut ranges = Vec::new();
    for term in query.split_whitespace() {
        let start = folded.find(term)?;
        ranges.push((start, start + term.len()));
    }
    if value.chars().take(321).count() <= 320 {
        return Some(value.trim().to_owned());
    }
    let chars = value.chars().collect::<Vec<_>>();
    let mut offsets = Vec::with_capacity(chars.len() + 1);
    let mut at = 0;
    for c in &chars {
        offsets.push(at);
        at += c.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    offsets.push(at);
    ranges.sort_unstable();
    ranges.dedup();
    let radius = (160 / ranges.len()).min(90);
    let mut end = 0;
    let mut evidence = String::new();
    for (first, last) in ranges {
        let start = offsets.partition_point(|&p| p <= first).saturating_sub(1 + radius);
        let next = (offsets.partition_point(|&p| p < last) + radius).min(chars.len());
        if next <= end {
            continue;
        }
        if start > end {
            evidence.push('…');
        }
        evidence.extend(&chars[start.max(end)..next]);
        end = next;
    }
    if end < chars.len() {
        evidence.push('…');
    }
    Some(evidence)
}
