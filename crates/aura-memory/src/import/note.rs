use super::safe_title;
use crate::{MemoryDocument, MemoryMetadata, MemoryScope};
use aura_domain_common::{MemoryId, UtcTimestamp};
use std::path::Path;
use time::{Date, PrimitiveDateTime, Time, format_description};

pub(super) struct SourceNote<'a> {
    pub body: &'a str,
    pub created_at: Option<UtcTimestamp>,
}

pub(super) fn parse(bytes: &[u8]) -> Result<SourceNote<'_>, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "文件不是 UTF-8。请转换编码后重新选择。")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    let mut body = text;
    let mut created_at = None;
    if let Some(first) = lines.next().filter(|line| line.trim_end_matches(['\r', '\n']) == "---") {
        let mut offset = first.len();
        for line in lines {
            if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
                body = &text[offset + line.len()..];
                created_at = source_date(&text[first.len()..offset]);
                break;
            }
            offset += line.len();
        }
    }
    if body.trim().is_empty() {
        return Err("文件没有可导入的正文。");
    }
    Ok(SourceNote { body, created_at })
}

fn source_date(header: &str) -> Option<UtcTimestamp> {
    for key in ["created_at", "created", "date"] {
        if let Some(date) = header
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                (name.trim_end() == key).then_some(value.trim().trim_matches(['"', '\'']))
            })
            .and_then(parse_date)
        {
            return Some(date);
        }
    }
    None
}

fn parse_date(value: &str) -> Option<UtcTimestamp> {
    if let Ok(date) = value.parse() {
        return Some(date);
    }
    let format = format_description::parse_borrowed::<2>("[year]-[month]-[day]").ok()?;
    let day = Date::parse(value, &format).ok()?;
    PrimitiveDateTime::new(day, Time::MIDNIGHT)
        .assume_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .ok()?
        .parse()
        .ok()
}

pub(super) fn document(
    source: SourceNote<'_>,
    path: &Path,
    scope: MemoryScope,
    id: MemoryId,
    timestamp: UtcTimestamp,
) -> MemoryDocument {
    let mut metadata = MemoryMetadata::new(scope, crate::writer::placement::CATEGORY.into());
    metadata.id = id;
    metadata.created_at = source.created_at.unwrap_or(timestamp);
    metadata.updated_at = metadata.created_at;
    if source.created_at.is_none() {
        metadata
            .user_properties
            .push("aura_unknown_fields:\n  - created_at\n  - updated_at".into());
    }
    let label = path.file_stem().and_then(|n| n.to_str()).unwrap_or("导入记忆");
    let bounded = safe_title(label).chars().take(160).collect::<String>();
    let encoded = serde_json::Value::String(bounded);
    metadata.user_properties.push(format!("aura_import_title: {encoded}"));
    MemoryDocument { metadata, body: source.body.to_owned() }
}
