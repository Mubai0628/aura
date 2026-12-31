use super::safe_title;
use crate::{MemoryDocument, MemoryFormatError, MemoryMetadata, MemoryScope, MemoryStatus};
use aura_domain_common::{MemoryId, UtcTimestamp};
use std::path::Path;
use time::{Date, PrimitiveDateTime, Time, format_description};

pub(super) const MISSING_FRONTMATTER_MSG: &str =
    "不是 Aura 规范格式记忆（缺少 Aura 元数据头部），可改用「其他 Agent 记忆」由默认模型整理导入。";
pub(super) const INVALID_FRONTMATTER_MSG: &str =
    "Aura 规范元数据不完整或格式有误，可改用「其他 Agent 记忆」由默认模型整理导入。";
pub(super) const TOO_LARGE_MSG: &str = "加上 Aura 属性后超过单条笔记上限。请缩短后重新选择。";
pub(super) const EMPTY_BODY_MSG: &str = "文件没有可导入的正文。";
pub(super) const INVALID_UTF8_MSG: &str = "文件不是 UTF-8。请转换编码后重新选择。";
pub(super) const CONTAINS_NUL_MSG: &str = "文件包含二进制空字节，无法作为文本导入。";

#[derive(Debug)]
pub(super) struct NativeParseIssue {
    pub message: &'static str,
    pub suggest_model_organize: bool,
}

pub(super) struct SourceNote<'a> {
    pub body: &'a str,
    pub created_at: Option<UtcTimestamp>,
}

fn decode_text(bytes: &[u8]) -> Result<&str, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID_UTF8_MSG)?;
    if text.contains('\0') {
        return Err(CONTAINS_NUL_MSG);
    }
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn strip_frontmatter_best_effort(text: &str) -> (&str, Option<UtcTimestamp>) {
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
    (body, created_at)
}

pub(super) fn parse_aura_native(bytes: &[u8]) -> Result<MemoryDocument, NativeParseIssue> {
    let text = decode_text(bytes)
        .map_err(|message| NativeParseIssue { message, suggest_model_organize: false })?;
    if text.trim().is_empty() {
        return Err(NativeParseIssue { message: EMPTY_BODY_MSG, suggest_model_organize: false });
    }
    let first_line = text.lines().next().map(str::trim_end);
    if first_line != Some("---") {
        return Err(NativeParseIssue {
            message: MISSING_FRONTMATTER_MSG,
            suggest_model_organize: true,
        });
    }
    match aura_memory_domain::parse(text) {
        Ok(doc) => {
            if doc.body.trim().is_empty() {
                return Err(NativeParseIssue {
                    message: EMPTY_BODY_MSG,
                    suggest_model_organize: false,
                });
            }
            Ok(doc)
        }
        Err(MemoryFormatError::TooLarge) => {
            Err(NativeParseIssue { message: TOO_LARGE_MSG, suggest_model_organize: false })
        }
        Err(_) => {
            let (body, _) = strip_frontmatter_best_effort(text);
            let has_readable_body = !body.trim().is_empty()
                && (body.len() < text.len()
                    || text.lines().skip(1).any(|line| !line.trim().is_empty()));
            if has_readable_body {
                Err(NativeParseIssue {
                    message: INVALID_FRONTMATTER_MSG,
                    suggest_model_organize: true,
                })
            } else {
                Err(NativeParseIssue { message: EMPTY_BODY_MSG, suggest_model_organize: false })
            }
        }
    }
}

pub(super) fn normalize_aura_native(
    mut doc: MemoryDocument,
    path: &Path,
    target_scope: MemoryScope,
    id: MemoryId,
) -> MemoryDocument {
    doc.metadata.id = id;
    doc.metadata.scope = target_scope;
    doc.metadata.status = MemoryStatus::Active;
    doc.metadata.source_sessions.clear();
    doc.metadata.source_events.clear();
    doc.metadata.related_ids.clear();
    doc.metadata.supersedes_ids.clear();
    doc.metadata.conflicts_with_ids.clear();
    let has_h1 = doc.body.lines().any(|line| line.trim().starts_with("# "));
    let has_import_title =
        doc.metadata.user_properties.iter().any(|field| field.starts_with("aura_import_title:"));
    if !has_h1 && !has_import_title {
        let label = path.file_stem().and_then(|n| n.to_str()).unwrap_or("导入记忆");
        let bounded = safe_title(label).chars().take(160).collect::<String>();
        let encoded = serde_json::Value::String(bounded);
        doc.metadata.user_properties.push(format!("aura_import_title: {encoded}"));
    }
    doc
}

pub(super) fn inspect_other_agent(bytes: &[u8]) -> Result<SourceNote<'_>, &'static str> {
    let text = decode_text(bytes)?;
    if text.trim().is_empty() {
        return Err(EMPTY_BODY_MSG);
    }
    let (body, created_at) = strip_frontmatter_best_effort(text);
    let content = if body.trim().is_empty() { text } else { body };
    Ok(SourceNote { body: content, created_at })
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
