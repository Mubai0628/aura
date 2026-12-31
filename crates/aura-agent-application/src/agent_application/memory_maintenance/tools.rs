//! Private deterministic tool definitions for end-of-turn memory organization.
use aura_domain_common::{Revision, ToolId};
use aura_memory::MemoryScope;
use aura_tool_contract::{
    ToolCanonicalName, ToolInputSchemaV1, ToolRegistrySnapshotRef, ToolSchemaSetSnapshotV1,
    ToolSchemaSnapshotV1, ToolVersion,
};
use serde_json::{Value, json};

pub(super) const TOOL_SEARCH: &str = "search_memories";
pub(super) const TOOL_READ: &str = "read_memory";
pub(super) const TOOL_EDIT: &str = "edit_memory";
pub(super) const TOOL_CREATE: &str = "create_memory";
pub(super) const TOOL_EVENT: &str = "record_event";

pub(super) const ALL_TOOL_NAMES: [&str; 5] =
    [TOOL_SEARCH, TOOL_READ, TOOL_EDIT, TOOL_CREATE, TOOL_EVENT];

pub(super) fn tool_id(name: &str) -> ToolId {
    ToolId::from_stable_name(&format!("aura.memory_maintenance.{name}"))
}

pub(super) fn fixed_tool_ids() -> Vec<ToolId> {
    let mut ids: Vec<ToolId> = ALL_TOOL_NAMES.iter().map(|name| tool_id(name)).collect();
    ids.sort();
    ids
}

pub(super) fn schema_set(
    registry: ToolRegistrySnapshotRef,
) -> anyhow::Result<ToolSchemaSetSnapshotV1> {
    let version = ToolVersion::new(None, Revision::INITIAL)
        .map_err(|_| anyhow::anyhow!("memory.tool_version_invalid"))?;
    let defs: [(&str, &str, Value); 5] = [
        (
            TOOL_SEARCH,
            "Search project and global memory vaults (hybrid keyword + semantic) when existing_memories and memory_catalog do not cover a topic. Returns matching notes with ref_id values.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Short topic, phrase, or filename/symbol to search for." },
                    "scope": { "type": "string", "enum": ["project", "global"], "description": "Optional vault scope filter." }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        ),
        (
            TOOL_READ,
            "Read the full body, category, tags, and metadata of an existing note by ref_id before editing a truncated or catalog-only note.",
            json!({
                "type": "object",
                "properties": {
                    "ref_id": { "type": "string", "description": "Short numeric reference ID from existing_memories, memory_catalog, or search_memories." }
                },
                "required": ["ref_id"],
                "additionalProperties": false
            }),
        ),
        (
            TOOL_EDIT,
            "Stage a targeted edit to an existing memory referenced by ref_id. Only supply fields you want to change; untouched body text, tags, and metadata are preserved. Multiple edit_memory calls for the same ref_id stack in order.",
            json!({
                "type": "object",
                "properties": {
                    "ref_id": { "type": "string", "description": "Short reference ID of the existing memory to edit." },
                    "title": { "type": "string", "description": "Optional replacement H1 title (no newlines)." },
                    "append_bullets": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Concise bullet points to append to the end of the note body."
                    },
                    "replace_text": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "old": { "type": "string", "description": "Exact unique snippet in the current note body." },
                                "new": { "type": "string", "description": "Replacement snippet." }
                            },
                            "required": ["old", "new"],
                            "additionalProperties": false
                        },
                        "description": "Targeted exact text replacements inside the existing body."
                    },
                    "body": { "type": "string", "description": "Full replacement Markdown body. Use only when a complete rewrite is truly needed." },
                    "add_tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Tags to add without removing existing tags."
                    },
                    "remove_tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Tags to remove."
                    },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Full replacement tag list (use add_tags/remove_tags instead unless replacing all tags)."
                    },
                    "category": {
                        "type": "string",
                        "enum": ["project", "architecture", "commands", "conventions", "decisions", "known-issues", "experience"],
                        "description": "Optional new category."
                    },
                    "importance": { "type": "integer", "description": "Optional importance 1..5 (3 is ordinary, 5 is critical)." },
                    "mode": {
                        "type": "string",
                        "enum": ["update", "supersede", "conflict"],
                        "description": "update (default) edits in place; supersede replaces an older fact with a new note; conflict preserves contradictory evidence."
                    },
                    "summary": { "type": "string", "description": "Optional one-sentence reason for this change." }
                },
                "required": ["ref_id"],
                "additionalProperties": false
            }),
        ),
        (
            TOOL_CREATE,
            "Stage a new durable memory note when no existing note in existing_memories or memory_catalog covers this topic. Aura assigns the ID and file path automatically.",
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short H1 title (no newlines)." },
                    "category": {
                        "type": "string",
                        "enum": ["project", "architecture", "commands", "conventions", "decisions", "known-issues", "experience"],
                        "description": "Note category."
                    },
                    "body": { "type": "string", "description": "Concise durable Markdown bullets (no secrets, dates, or transient counts)." },
                    "scope": { "type": "string", "enum": ["project", "global"], "description": "Defaults to project; use global only when useful across projects." },
                    "tags": { "type": "array", "items": { "type": "string" }, "description": "Optional short lowercase tags." },
                    "importance": { "type": "integer", "description": "Optional importance 1..5 (default 3)." },
                    "summary": { "type": "string", "description": "Optional one-sentence basis from this task." }
                },
                "required": ["title", "category", "body"],
                "additionalProperties": false
            }),
        ),
        (
            TOOL_EVENT,
            "Stage a concise one-sentence project milestone event (at most 3 per turn).",
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short milestone title (no newlines)." },
                    "summary": { "type": "string", "description": "One concise sentence describing the milestone." }
                },
                "required": ["title", "summary"],
                "additionalProperties": false
            }),
        ),
    ];

    let mut tools = Vec::with_capacity(defs.len());
    for (name, description, schema) in defs {
        tools.push(
            ToolSchemaSnapshotV1::new(
                tool_id(name),
                version.clone(),
                ToolCanonicalName::new(name)?,
                description.to_owned(),
                ToolInputSchemaV1::new(schema)?,
                false,
            )
            .map_err(|error| anyhow::anyhow!("memory.tool_schema_invalid: {error}"))?,
        );
    }
    tools.sort_by_key(|tool| tool.tool_id);
    ToolSchemaSetSnapshotV1::new(registry, tools)
        .map_err(|error| anyhow::anyhow!("memory.tool_set_invalid: {error}"))
}

fn parse_object(raw: &str) -> Result<serde_json::Map<String, Value>, String> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("arguments must be a JSON object".into()),
        Err(error) => Err(format!("invalid JSON arguments: {error}")),
    }
}

fn reject_unknown(map: &serde_json::Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown argument \"{key}\""));
        }
    }
    Ok(())
}

fn opt_string(map: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("argument \"{key}\" must be a string")),
    }
}

fn req_string(map: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    opt_string(map, key)?.ok_or_else(|| format!("missing required argument \"{key}\""))
}

fn opt_string_vec(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(s) => out.push(s.clone()),
                    _ => return Err(format!("argument \"{key}\" entries must be strings")),
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("argument \"{key}\" must be an array of strings")),
    }
}

fn opt_scope(
    map: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<MemoryScope>, String> {
    match opt_string(map, key)?.as_deref() {
        None => Ok(None),
        Some("project") => Ok(Some(MemoryScope::Project)),
        Some("global") => Ok(Some(MemoryScope::Global)),
        Some(other) => Err(format!("invalid scope \"{other}\"; use \"project\" or \"global\"")),
    }
}

fn opt_u8(map: &serde_json::Map<String, Value>, key: &str) -> Result<Option<u8>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u8::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| format!("argument \"{key}\" must be an integer between 1 and 5")),
        Some(_) => Err(format!("argument \"{key}\" must be an integer")),
    }
}

#[derive(Debug)]
pub(super) struct SearchMemoriesArgs {
    pub query: String,
    pub scope: Option<MemoryScope>,
}

impl SearchMemoriesArgs {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let map = parse_object(raw)?;
        reject_unknown(&map, &["query", "scope", "aura_purpose"])?;
        let query = req_string(&map, "query")?;
        if query.trim().is_empty() {
            return Err("query cannot be empty".into());
        }
        Ok(Self { query, scope: opt_scope(&map, "scope")? })
    }
}

#[derive(Debug)]
pub(super) struct ReadMemoryArgs {
    pub ref_id: String,
}

impl ReadMemoryArgs {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let map = parse_object(raw)?;
        reject_unknown(&map, &["ref_id", "aura_purpose"])?;
        Ok(Self { ref_id: req_string(&map, "ref_id")? })
    }
}

#[derive(Debug)]
pub(super) struct ReplaceSnippet {
    pub old: String,
    pub new: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum EditMode {
    #[default]
    Update,
    Supersede,
    Conflict,
}

#[derive(Debug)]
pub(super) struct EditMemoryArgs {
    pub ref_id: String,
    pub title: Option<String>,
    pub append_bullets: Vec<String>,
    pub replace_text: Vec<ReplaceSnippet>,
    pub body: Option<String>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
    pub tags: Option<Vec<String>>,
    pub category: Option<String>,
    pub importance: Option<u8>,
    pub mode: Option<EditMode>,
    pub summary: Option<String>,
    pub aura_purpose: Option<String>,
}

impl EditMemoryArgs {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let map = parse_object(raw)?;
        reject_unknown(
            &map,
            &[
                "ref_id",
                "title",
                "append_bullets",
                "replace_text",
                "body",
                "add_tags",
                "remove_tags",
                "tags",
                "category",
                "importance",
                "mode",
                "summary",
                "aura_purpose",
            ],
        )?;
        let replace_text = match map.get("replace_text") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let Value::Object(obj) = item else {
                        return Err(
                            "each replace_text entry must be an object with old and new".into()
                        );
                    };
                    reject_unknown(obj, &["old", "new"])?;
                    out.push(ReplaceSnippet {
                        old: req_string(obj, "old")?,
                        new: req_string(obj, "new")?,
                    });
                }
                out
            }
            Some(_) => return Err("replace_text must be an array of {old, new} objects".into()),
        };
        let mode = match opt_string(&map, "mode")?.as_deref() {
            None => None,
            Some("update") => Some(EditMode::Update),
            Some("supersede") => Some(EditMode::Supersede),
            Some("conflict") => Some(EditMode::Conflict),
            Some(other) => {
                return Err(format!(
                    "invalid mode \"{other}\"; use \"update\", \"supersede\", or \"conflict\""
                ));
            }
        };
        Ok(Self {
            ref_id: req_string(&map, "ref_id")?,
            title: opt_string(&map, "title")?,
            append_bullets: opt_string_vec(&map, "append_bullets")?.unwrap_or_default(),
            replace_text,
            body: opt_string(&map, "body")?,
            add_tags: opt_string_vec(&map, "add_tags")?.unwrap_or_default(),
            remove_tags: opt_string_vec(&map, "remove_tags")?.unwrap_or_default(),
            tags: opt_string_vec(&map, "tags")?,
            category: opt_string(&map, "category")?,
            importance: opt_u8(&map, "importance")?,
            mode,
            summary: opt_string(&map, "summary")?,
            aura_purpose: opt_string(&map, "aura_purpose")?,
        })
    }
}

#[derive(Debug)]
pub(super) struct CreateMemoryArgs {
    pub title: String,
    pub category: String,
    pub body: String,
    pub scope: Option<MemoryScope>,
    pub tags: Vec<String>,
    pub importance: Option<u8>,
    pub summary: Option<String>,
    pub aura_purpose: Option<String>,
}

impl CreateMemoryArgs {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let map = parse_object(raw)?;
        reject_unknown(
            &map,
            &[
                "title",
                "category",
                "body",
                "scope",
                "tags",
                "importance",
                "summary",
                "aura_purpose",
            ],
        )?;
        Ok(Self {
            title: req_string(&map, "title")?,
            category: req_string(&map, "category")?,
            body: req_string(&map, "body")?,
            scope: opt_scope(&map, "scope")?,
            tags: opt_string_vec(&map, "tags")?.unwrap_or_default(),
            importance: opt_u8(&map, "importance")?,
            summary: opt_string(&map, "summary")?,
            aura_purpose: opt_string(&map, "aura_purpose")?,
        })
    }
}

#[derive(Debug)]
pub(super) struct RecordEventArgs {
    pub title: String,
    pub summary: String,
}

impl RecordEventArgs {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let map = parse_object(raw)?;
        reject_unknown(&map, &["title", "summary", "aura_purpose"])?;
        Ok(Self { title: req_string(&map, "title")?, summary: req_string(&map, "summary")? })
    }
}
