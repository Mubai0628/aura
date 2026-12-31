//! Track A structured tool definitions and deterministic field-level validation for
//! `OtherAgent` memory imports.

use std::collections::BTreeSet;

use aura_memory::StagedImportDocument;
use aura_model_service::p05::memory_import::MemoryImportToolSpec;
use serde_json::{Value, json};

pub(super) const TOOL_STAGE_NOTE: &str = "stage_import_note";
pub(super) const TOOL_SKIP_FILE: &str = "skip_import_file";

pub(super) const ALLOWED_CATEGORIES: [&str; 7] = [
    "project",
    "architecture",
    "commands",
    "conventions",
    "decisions",
    "known-issues",
    "experience",
];

const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_BYTES: usize = 65_536;
const MAX_TAGS: usize = 12;
const MAX_TAG_CHARS: usize = 40;
const MAX_SKIP_REASON_CHARS: usize = 300;

pub(super) fn tool_specs() -> Vec<MemoryImportToolSpec> {
    vec![
        MemoryImportToolSpec {
            name: TOOL_STAGE_NOTE,
            description: "Stage one atomic, Aura-standard memory note extracted from the source file.",
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["title", "category", "body"],
                "properties": {
                    "title": {
                        "type": "string",
                        "description": "Concise single-line title (<= 120 chars)."
                    },
                    "category": {
                        "type": "string",
                        "enum": ALLOWED_CATEGORIES,
                        "description": "Aura memory category."
                    },
                    "body": {
                        "type": "string",
                        "description": "Concise Markdown body starting with '# <title>' and bullet points. No YAML frontmatter."
                    },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": MAX_TAGS,
                        "description": "Short topic tags."
                    },
                    "importance": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 5,
                        "description": "1-5; use 4-5 for durable user preferences, rules, and key decisions."
                    },
                    "standing": {
                        "type": "boolean",
                        "description": "True only for always-on user preferences or hard project rules."
                    }
                }
            }),
        },
        MemoryImportToolSpec {
            name: TOOL_SKIP_FILE,
            description: "Skip this source file when it has no durable memory value, only secrets, or duplicates existing notes.",
            parameters: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["reason"],
                "properties": {
                    "reason": {
                        "type": "string",
                        "description": "Concise explanation for skipping this file."
                    }
                }
            }),
        },
    ]
}

pub(super) fn validate_staged_note(args: &Value) -> Result<StagedImportDocument, String> {
    let Some(obj) = args.as_object() else {
        return Err(
            "arguments must be a valid JSON object matching stage_import_note schema".to_owned()
        );
    };
    let mut errors = Vec::new();

    let title = match obj.get("title").and_then(Value::as_str) {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                errors.push("title must be non-empty".to_owned());
                String::new()
            } else if trimmed.chars().count() > MAX_TITLE_CHARS {
                errors.push(format!("title exceeds {MAX_TITLE_CHARS} characters"));
                String::new()
            } else if trimmed.chars().any(char::is_control) {
                errors.push("title must not contain control characters or newlines".to_owned());
                String::new()
            } else {
                trimmed.to_owned()
            }
        }
        None => {
            errors.push("title is required and must be a string".to_owned());
            String::new()
        }
    };

    let category = match obj.get("category").and_then(Value::as_str) {
        Some(raw) => {
            let trimmed = raw.trim();
            if ALLOWED_CATEGORIES.contains(&trimmed) {
                trimmed.to_owned()
            } else {
                errors.push(format!(
                    "category '{trimmed}' is invalid; must be one of: {}",
                    ALLOWED_CATEGORIES.join(", ")
                ));
                String::new()
            }
        }
        None => {
            errors.push(format!(
                "category is required and must be one of: {}",
                ALLOWED_CATEGORIES.join(", ")
            ));
            String::new()
        }
    };

    let body = match obj.get("body").and_then(Value::as_str) {
        Some(raw) => {
            let stripped = strip_leading_frontmatter(raw).trim();
            if stripped.is_empty() {
                errors.push(
                    "body must be non-empty Markdown content (without YAML frontmatter)".to_owned(),
                );
                String::new()
            } else if stripped.len() > MAX_BODY_BYTES {
                errors.push(format!("body exceeds {MAX_BODY_BYTES} bytes"));
                String::new()
            } else {
                stripped.to_owned()
            }
        }
        None => {
            errors.push("body is required and must be a string".to_owned());
            String::new()
        }
    };

    let tags = match obj.get("tags") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            let mut seen = BTreeSet::new();
            let mut cleaned = Vec::new();
            for item in items {
                let Some(raw_tag) = item.as_str() else {
                    errors.push("every entry in tags must be a string".to_owned());
                    break;
                };
                let tag = raw_tag.trim().replace(['\r', '\n'], " ");
                if tag.is_empty() {
                    continue;
                }
                if tag.chars().count() > MAX_TAG_CHARS {
                    errors.push(format!("tag '{tag}' exceeds {MAX_TAG_CHARS} characters"));
                    break;
                }
                if seen.insert(tag.to_ascii_lowercase()) && cleaned.len() < MAX_TAGS {
                    cleaned.push(tag);
                }
            }
            cleaned
        }
        Some(_) => {
            errors.push("tags must be an array of strings".to_owned());
            Vec::new()
        }
    };

    let importance = match obj.get("importance") {
        None | Some(Value::Null) => 3_u8,
        Some(value) => match value.as_u64() {
            Some(n) if (1..=5).contains(&n) => n as u8,
            _ => {
                errors.push("importance must be an integer between 1 and 5".to_owned());
                3_u8
            }
        },
    };

    let standing = match obj.get("standing") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            errors.push("standing must be a boolean".to_owned());
            false
        }
    };

    if !title.is_empty() && aura_secret_scanner::detect_text(&title).is_some() {
        errors.push(
            "title appears to contain a secret or credential; remove sensitive values".to_owned(),
        );
    }
    if !body.is_empty() && aura_secret_scanner::detect_text(&body).is_some() {
        errors.push(
            "body appears to contain a secret or credential; remove sensitive values".to_owned(),
        );
    }

    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok(StagedImportDocument { title, body, category, tags, importance, standing })
}

pub(super) fn validate_skip_file(args: &Value) -> Result<String, String> {
    let Some(obj) = args.as_object() else {
        return Err("arguments must be a valid JSON object with a 'reason' field".to_owned());
    };
    let Some(raw) = obj.get("reason").and_then(Value::as_str) else {
        return Err("reason is required and must be a non-empty string".to_owned());
    };
    let trimmed = raw.trim().replace(['\r', '\n'], " ");
    if trimmed.is_empty() {
        return Err("reason must be non-empty".to_owned());
    }
    Ok(trimmed.chars().take(MAX_SKIP_REASON_CHARS).collect())
}

fn strip_leading_frontmatter(raw: &str) -> &str {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let Some(after_open) =
        trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n"))
    else {
        return trimmed;
    };
    if let Some(pos) = after_open.find("\n---\n") {
        return &after_open[pos + 5..];
    }
    if let Some(pos) = after_open.find("\n---\r\n") {
        return &after_open[pos + 6..];
    }
    trimmed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_good_note_and_strips_leaked_frontmatter() {
        let note = validate_staged_note(&json!({
            "title": "Build Commands",
            "category": "commands",
            "body": "---\ntitle: ignored\n---\n# Build Commands\n- Run pnpm dev",
            "tags": ["build", "Build", "pnpm"],
            "importance": 4,
            "standing": true
        }))
        .expect("valid note");
        assert_eq!(note.title, "Build Commands");
        assert_eq!(note.category, "commands");
        assert_eq!(note.body, "# Build Commands\n- Run pnpm dev");
        assert_eq!(note.tags, vec!["build", "pnpm"]);
        assert_eq!(note.importance, 4);
        assert!(note.standing);
    }

    #[test]
    fn rejects_invalid_category_out_of_range_importance_and_secrets() {
        let err = validate_staged_note(&json!({
            "title": "",
            "category": "invalid-cat",
            "body": "API key sk-1234567890abcdef1234567890abcdef",
            "importance": 9
        }))
        .expect_err("expected validation error");
        assert!(err.contains("title"));
        assert!(err.contains("category"));
        assert!(err.contains("importance"));
        assert!(err.contains("secret"));
    }

    #[test]
    fn validates_skip_file_reason() {
        assert_eq!(
            validate_skip_file(&json!({ "reason": "pure log" })).expect("valid skip reason"),
            "pure log"
        );
        assert!(validate_skip_file(&json!({ "reason": "   " })).is_err());
        assert!(validate_skip_file(&Value::Null).is_err());
    }
}
