//! Deliberately flat YAML: scalar fields and scalar sequences, no tags, aliases,
//! objects or executable YAML types. JSON quoting is valid YAML and is used on write.
use crate::{
    MAX_NOTE_BYTES, MAX_STORED_NOTE_BYTES, MemoryDocument, MemoryFormatError, MemoryMetadata,
};
use serde_json::{Map, Value};

const ARRAYS: &[&str] = &[
    "source_sessions",
    "source_events",
    "tags",
    "related_ids",
    "supersedes_ids",
    "conflicts_with_ids",
];
const NUMBERS: &[&str] = &["schema_version", "confidence", "importance", "recall_weight"];
const UNKNOWN_FIELDS: &str = "aura_unknown_fields";
const APPLIES: &str = "aura_applies";
const STRUCTURED: &str = "aura_structured_evidence";
/// Aura's schema, in the stable order it writes. Every other flat property is
/// the user's (Obsidian `aliases`, `cssclasses`, their own fields) and is kept.
const SCHEMA: &[&str] = &[
    "schema_version",
    "id",
    "scope",
    "category",
    "status",
    "confidence",
    "importance",
    "recall_weight",
    "created_at",
    "updated_at",
    "last_confirmed_at",
    "source_sessions",
    "source_events",
    "tags",
    "related_ids",
    "supersedes_ids",
    "conflicts_with_ids",
];

/// Who the next `- item` line belongs to.
enum Items {
    None,
    Schema(String),
    User(usize),
}

pub fn parse(text: &str) -> Result<MemoryDocument, MemoryFormatError> {
    let (mut fields, body, user) = parse_fields(text)?;
    fields.entry("importance").or_insert(Value::from(3));
    fields.entry("recall_weight").or_insert(Value::from(1.0));
    let mut metadata: MemoryMetadata = serde_json::from_value(Value::Object(fields))
        .map_err(|_| MemoryFormatError::Invalid("schema"))?;
    metadata.validate()?;
    metadata.user_properties = user;
    Ok(MemoryDocument { metadata, body: body.replace("\r\n", "\n") })
}

type Fields<'a> = (Map<String, Value>, &'a str, Vec<String>);

fn check_stored_size(bytes: usize, status: Option<&str>) -> Result<(), MemoryFormatError> {
    let reserve = match status {
        Some(value @ ("archived" | "forgotten" | "superseded" | "conflicted")) => {
            value.len() - "active".len()
        }
        _ => 0,
    };
    if bytes > MAX_NOTE_BYTES + reserve { Err(MemoryFormatError::TooLarge) } else { Ok(()) }
}

fn parse_fields(text: &str) -> Result<Fields<'_>, MemoryFormatError> {
    if text.len() > MAX_STORED_NOTE_BYTES {
        return Err(MemoryFormatError::TooLarge);
    }
    let source = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = source.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return Err(MemoryFormatError::Frontmatter(1));
    }
    let mut fields = Map::new();
    let mut user: Vec<String> = vec![];
    let mut user_keys = std::collections::BTreeSet::new();
    let mut items = Items::None;
    let mut body_at = source.find('\n').map_or(source.len(), |i| i + 1);
    let mut ended = false;
    for (index, line) in lines.enumerate() {
        body_at += line.len();
        let raw = line.trim_end();
        if raw == "---" {
            ended = true;
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let item = scalar(item, index + 2)?;
            match &items {
                Items::Schema(key) => fields
                    .get_mut(key)
                    .and_then(Value::as_array_mut)
                    .ok_or(MemoryFormatError::Frontmatter(index + 2))?
                    .push(Value::String(item)),
                Items::User(at) => {
                    user[*at].push('\n');
                    user[*at].push_str(raw);
                }
                Items::None => return Err(MemoryFormatError::Frontmatter(index + 2)),
            }
            continue;
        }
        if raw.starts_with(char::is_whitespace) {
            return Err(MemoryFormatError::Frontmatter(index + 2));
        }
        let (key, value) = raw.split_once(':').ok_or(MemoryFormatError::Frontmatter(index + 2))?;
        if fields.contains_key(key) || user_keys.contains(key) {
            return Err(MemoryFormatError::Frontmatter(index + 2));
        }
        let value = strip_comment(value).trim();
        items = Items::None;
        if !SCHEMA.contains(&key) {
            // A user property stays exactly as written, but only if it is flat:
            // a scalar, a flow list, or a block list on the following lines.
            if !user_key(key) {
                return Err(MemoryFormatError::Frontmatter(index + 2));
            }
            if value.is_empty() {
                items = Items::User(user.len());
            } else if value.starts_with('[') {
                sequence(value, index + 2)?;
            } else {
                scalar(value, index + 2)?;
            }
            user_keys.insert(key.to_owned());
            user.push(raw.to_owned());
            continue;
        }
        let parsed = if ARRAYS.contains(&key) {
            items = Items::Schema(key.to_owned());
            Value::Array(sequence(value, index + 2)?.into_iter().map(Value::String).collect())
        } else if NUMBERS.contains(&key) {
            let number: Value = serde_json::from_str(value)
                .map_err(|_| MemoryFormatError::Frontmatter(index + 2))?;
            if !number.is_number() {
                return Err(MemoryFormatError::Frontmatter(index + 2));
            }
            number
        } else if key == "last_confirmed_at" && matches!(value, "null" | "~" | "") {
            Value::Null
        } else {
            Value::String(scalar(value, index + 2)?)
        };
        fields.insert(key.to_owned(), parsed);
    }
    if !ended {
        return Err(MemoryFormatError::Invalid("unterminated frontmatter"));
    }
    check_stored_size(text.len(), fields.get("status").and_then(Value::as_str))?;
    Ok((fields, &source[body_at..], user))
}

impl MemoryMetadata {
    pub(super) fn structured_property(&self) -> Option<&str> {
        self.user_properties.iter().find_map(|property| {
            let (key, _) = property.split_once(':')?;
            (key == STRUCTURED).then_some(property.as_str())
        })
    }

    pub(super) fn put_structured_property(&mut self, quoted: String) {
        let line = format!("{STRUCTURED}: {quoted}");
        if let Some(property) = self
            .user_properties
            .iter_mut()
            .find(|property| property.split_once(':').is_some_and(|(key, _)| key == STRUCTURED))
        {
            *property = line;
        } else {
            self.user_properties.push(line);
        }
    }

    pub fn legacy_aliases(&self) -> Vec<String> {
        self.user_properties
            .iter()
            .find_map(|property| {
                let (key, value) = property.lines().next()?.split_once(':')?;
                if key != "aliases" {
                    return None;
                }
                let value = strip_comment(value).trim();
                let aliases = if value.is_empty() {
                    property
                        .lines()
                        .skip(1)
                        .take(16)
                        .filter_map(|line| scalar(line.trim_start().strip_prefix("- ")?, 1).ok())
                        .collect()
                } else if value.starts_with('[') {
                    sequence(value, 1).ok()?
                } else {
                    vec![scalar(value, 1).ok()?]
                };
                let mut seen = std::collections::BTreeSet::new();
                Some(
                    aliases
                        .into_iter()
                        .filter(|alias| {
                            !alias.trim().is_empty()
                                && alias.len() <= 256
                                && aura_secret_scanner::detect_text(alias).is_none()
                                && seen.insert(alias.to_lowercase())
                        })
                        .take(16)
                        .collect(),
                )
            })
            .unwrap_or_default()
    }

    pub fn always_applies(&self) -> bool {
        self.user_properties.iter().any(|property| {
            let Some((key, value)) = property.lines().next().and_then(|line| line.split_once(':'))
            else {
                return false;
            };
            key == APPLIES && scalar(value, 1).is_ok_and(|value| value == "always")
        })
    }

    pub fn set_always_applies(&mut self, enabled: bool) {
        self.user_properties
            .retain(|property| !property.split_once(':').is_some_and(|(key, _)| key == APPLIES));
        if enabled {
            self.user_properties.push(format!("{APPLIES}: always"));
        }
    }

    pub fn unknown_fields(&self) -> Vec<String> {
        self.user_properties.iter().find_map(|property| unknown_names(property)).unwrap_or_default()
    }

    /// A placeholder stays unknown only while it keeps the value the repair wrote; a value an
    /// update writes is known, and the marker goes once no name is left.
    pub fn settle_unknown_fields(&mut self, previous: &MemoryMetadata) {
        let unknown = self.unknown_fields();
        let at = self.user_properties.iter().position(|property| {
            property.split_once(':').is_some_and(|(key, _)| key == UNKNOWN_FIELDS)
        });
        let Some(at) = at.filter(|_| !unknown.is_empty()) else { return };
        let (Ok(Value::Object(now)), Ok(Value::Object(before))) =
            (serde_json::to_value(&*self), serde_json::to_value(previous))
        else {
            return;
        };
        let kept: Vec<_> =
            unknown.into_iter().filter(|name| now.get(name) == before.get(name)).collect();
        if kept.is_empty() {
            self.user_properties.remove(at);
        } else if let Ok(value) = serde_json::to_string(&kept) {
            self.user_properties[at] = format!("{UNKNOWN_FIELDS}: {value}");
        }
    }
}

fn unknown_names(property: &str) -> Option<Vec<String>> {
    let mut lines = property.lines();
    let (key, value) = lines.next()?.split_once(':')?;
    if key != UNKNOWN_FIELDS {
        return None;
    }
    let value = strip_comment(value).trim();
    if value.is_empty() {
        lines.map(|line| scalar(line.trim_start().strip_prefix("- ")?, 1).ok()).collect()
    } else if value.starts_with('[') {
        sequence(value, 1).ok()
    } else {
        scalar(value, 1).ok().map(|field| vec![field])
    }
}

/// Property names as Obsidian writes them, never a YAML indicator or a nested key.
fn user_key(key: &str) -> bool {
    const INDICATORS: &[char] = &[
        '-', '?', '[', ']', '{', '}', ',', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`',
    ];
    !key.is_empty()
        && key.len() <= 128
        && key == key.trim()
        && !key.starts_with(INDICATORS)
        && !key.chars().any(char::is_control)
}

/// Only missing defaults are supplied. Invalid existing values, unknown fields
/// and malformed YAML remain manual work; the Markdown body is never rewritten.
pub fn repair_missing_fields(
    text: &str,
    scope: crate::MemoryScope,
    category: &str,
) -> Result<Option<(MemoryDocument, Vec<String>)>, MemoryFormatError> {
    let (mut fields, body, user) = if text.trim_start_matches('\u{feff}').starts_with("---") {
        parse_fields(text)?
    } else {
        (Map::new(), text, vec![])
    };
    let Value::Object(defaults) = serde_json::to_value(MemoryMetadata::new(scope, category.into()))
        .map_err(|_| MemoryFormatError::Invalid("schema"))?
    else {
        return Err(MemoryFormatError::Invalid("schema"));
    };
    let mut changes = vec![];
    let mut added = Vec::new();
    for (key, value) in defaults {
        if !fields.contains_key(&key) {
            let detail = if matches!(key.as_str(), "created_at" | "updated_at") {
                "（按修复时间占位）"
            } else {
                ""
            };
            changes.push(format!("补全 {key}{detail}"));
            added.push(key.clone());
            fields.insert(key, value);
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let mut metadata: MemoryMetadata = serde_json::from_value(Value::Object(fields))
        .map_err(|_| MemoryFormatError::Invalid("existing field requires manual repair"))?;
    metadata.validate()?;
    metadata.user_properties = user;
    added.extend(metadata.unknown_fields());
    added.sort_unstable();
    added.dedup();
    let value =
        serde_json::to_string(&added).map_err(|_| MemoryFormatError::Invalid("unknown fields"))?;
    let marker = format!("{UNKNOWN_FIELDS}: {value}");
    if let Some(property) = metadata
        .user_properties
        .iter_mut()
        .find(|property| property.split_once(':').is_some_and(|(key, _)| key == UNKNOWN_FIELDS))
    {
        *property = marker;
    } else {
        metadata.user_properties.push(marker);
    }
    if metadata.scope != scope {
        return Err(MemoryFormatError::Invalid("scope"));
    }
    Ok(Some((MemoryDocument { metadata, body: body.to_owned() }, changes)))
}

/// Replaces the status scalar in validated Markdown. Other fields, comments, the BOM,
/// line endings and the entire body retain their original bytes.
pub fn replace_status(
    text: &str,
    status: crate::MemoryStatus,
) -> Result<String, MemoryFormatError> {
    let name = serde_json::to_value(status).map_err(|_| MemoryFormatError::Invalid("status"))?;
    let name = name.as_str().ok_or(MemoryFormatError::Invalid("status"))?;
    let mut offset = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if i > 0 {
            if line.trim_end() == "---" {
                break;
            }
            if let Some(value) = line.strip_prefix("status:") {
                let scalar = strip_comment(value).trim();
                let start = offset + "status:".len() + value.len() - value.trim_start().len();
                let quoted = scalar.starts_with(['\'', '"']);
                let inset = usize::from(quoted);
                if scalar.len() < 1 + 2 * inset {
                    return Err(MemoryFormatError::Invalid("status"));
                }
                let mut changed = text.to_owned();
                changed.replace_range(start + inset..start + scalar.len() - inset, name);
                check_stored_size(changed.len(), Some(name))?;
                return Ok(changed);
            }
        }
        offset += line.len();
    }
    Err(MemoryFormatError::Invalid("status"))
}

pub fn render(note: &MemoryDocument) -> Result<String, MemoryFormatError> {
    render_with_weights(note, true, true)
}

pub fn render_with_weights(
    note: &MemoryDocument,
    importance: bool,
    recall_weight: bool,
) -> Result<String, MemoryFormatError> {
    note.metadata.validate()?;
    let Value::Object(fields) =
        serde_json::to_value(&note.metadata).map_err(|_| MemoryFormatError::Invalid("schema"))?
    else {
        return Err(MemoryFormatError::Invalid("schema"));
    };
    let mut text = String::from("---\n");
    // Stable field order is canonical for Aura, but never the identity of a note.
    for &key in SCHEMA {
        if (key == "importance" && !importance) || (key == "recall_weight" && !recall_weight) {
            continue;
        }
        text.push_str(key);
        text.push_str(": ");
        text.push_str(&fields[key].to_string());
        text.push('\n');
    }
    for property in &note.metadata.user_properties {
        text.push_str(property);
        text.push('\n');
    }
    text.push_str("---\n");
    text.push_str(&note.body);
    check_stored_size(text.len(), fields["status"].as_str())?;
    Ok(text)
}

fn scalar(value: &str, line: usize) -> Result<String, MemoryFormatError> {
    let value = strip_comment(value).trim();
    if value.starts_with('"') {
        return serde_json::from_str::<String>(value)
            .map_err(|_| MemoryFormatError::Frontmatter(line));
    }
    if let Some(inner) = value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Ok(inner.replace("''", "'"));
    }
    if value.is_empty()
        || value.starts_with(['&', '*', '!', '{', '[', '|', '>', '\''])
        || value.contains('\0')
    {
        return Err(MemoryFormatError::Frontmatter(line));
    }
    Ok(value.to_owned())
}

fn sequence(value: &str, line: usize) -> Result<Vec<String>, MemoryFormatError> {
    if value.is_empty() {
        return Ok(vec![]);
    }
    let inner = value
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or(MemoryFormatError::Frontmatter(line))?;
    if inner.trim().is_empty() {
        return Ok(vec![]);
    }
    let mut result = vec![];
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == ',' {
            result.push(scalar(inner[start..i].trim(), line)?);
            start = i + 1;
        }
    }
    if quote.is_some() {
        return Err(MemoryFormatError::Frontmatter(line));
    }
    result.push(scalar(inner[start..].trim(), line)?);
    Ok(result)
}

pub(crate) fn strip_comment(value: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == '#' && (i == 0 || value[..i].ends_with(char::is_whitespace)) {
            return &value[..i];
        }
    }
    value
}
