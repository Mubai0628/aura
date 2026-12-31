//! In-memory reference registry and staged draft patcher for memory maintenance.
use super::tools::{CreateMemoryArgs, EditMemoryArgs, EditMode, RecordEventArgs};
use aura_domain_common::{MemoryId, WorkspacePath};
use aura_memory::{
    MEMORY_MAINTENANCE_OUTPUT_VERSION, MemoryCandidate, MemoryCandidateContent,
    MemoryEventCandidate, MemoryMaintenanceOutput, MemoryScope, recall::MaintenanceNoteSnapshot,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_MEMORY_MUTATIONS: usize = 5;
pub(super) const MAX_EVENTS: usize = 3;
pub(super) const EXPANDED_FULL_BODY_CHARS: usize = 1_200;
pub(super) const EXPANDED_PREVIEW_CHARS: usize = 600;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_TITLE_CHARS: usize = 120;
const MAX_EVENT_TITLE_CHARS: usize = 200;
const MAX_BASIS_CHARS: usize = 1_500;
const MAX_TAGS: usize = 32;

const ALLOWED_CATEGORIES: [&str; 7] = [
    "project",
    "architecture",
    "commands",
    "conventions",
    "decisions",
    "known-issues",
    "experience",
];

#[derive(Clone, Debug)]
pub(super) struct KnownRef {
    pub ref_id: String,
    pub scope: MemoryScope,
    pub id: MemoryId,
    pub full: Option<MaintenanceNoteSnapshot>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct RefRegistry {
    next_id: usize,
    by_ref: BTreeMap<String, KnownRef>,
    by_key: BTreeMap<(u8, MemoryId), String>,
}

fn scope_key(scope: MemoryScope) -> u8 {
    match scope {
        MemoryScope::Project => 0,
        MemoryScope::Global => 1,
    }
}

pub(super) fn normalize_ref_id(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed.strip_prefix('#').unwrap_or(trimmed).trim().to_owned()
}

impl RefRegistry {
    pub(super) fn register_catalog(&mut self, scope: MemoryScope, id: MemoryId) -> String {
        let key = (scope_key(scope), id);
        if let Some(existing) = self.by_key.get(&key) {
            return existing.clone();
        }
        self.next_id += 1;
        let ref_id = self.next_id.to_string();
        self.by_key.insert(key, ref_id.clone());
        self.by_ref
            .insert(ref_id.clone(), KnownRef { ref_id: ref_id.clone(), scope, id, full: None });
        ref_id
    }

    pub(super) fn register_snapshot(
        &mut self,
        scope: MemoryScope,
        snapshot: MaintenanceNoteSnapshot,
    ) -> String {
        let key = (scope_key(scope), snapshot.id);
        let ref_id = if let Some(existing) = self.by_key.get(&key) {
            existing.clone()
        } else {
            self.next_id += 1;
            let ref_id = self.next_id.to_string();
            self.by_key.insert(key, ref_id.clone());
            ref_id
        };
        self.by_ref.insert(
            ref_id.clone(),
            KnownRef { ref_id: ref_id.clone(), scope, id: snapshot.id, full: Some(snapshot) },
        );
        ref_id
    }

    pub(super) fn get(&self, raw_ref_id: &str) -> Option<&KnownRef> {
        self.by_ref.get(&normalize_ref_id(raw_ref_id))
    }

    pub(super) fn set_snapshot(&mut self, scope: MemoryScope, snapshot: MaintenanceNoteSnapshot) {
        self.register_snapshot(scope, snapshot);
    }
}

#[derive(Clone, Debug)]
struct StagedEdit {
    draft_id: String,
    ref_id: String,
    scope: MemoryScope,
    target: MemoryId,
    expected_hash: String,
    original_path: String,
    mode: EditMode,
    category: String,
    body: String,
    tags: Vec<String>,
    importance: u8,
    basis: String,
}

#[derive(Clone, Debug)]
struct StagedCreate {
    scope: MemoryScope,
    path: WorkspacePath,
    category: String,
    body: String,
    tags: Vec<String>,
    importance: u8,
    basis: String,
}

#[derive(Clone, Debug)]
struct StagedEvent {
    title: String,
    summary: String,
}

#[derive(Clone, Debug, Default)]
pub(super) struct DraftStaging {
    next_draft: usize,
    edits: Vec<StagedEdit>,
    creates: Vec<StagedCreate>,
    events: Vec<StagedEvent>,
}

impl DraftStaging {
    pub(super) fn has_valid_mutations(&self) -> bool {
        !self.edits.is_empty() || !self.creates.is_empty() || !self.events.is_empty()
    }

    pub(super) fn mutation_count(&self) -> usize {
        self.edits.len() + self.creates.len()
    }

    pub(super) fn event_count(&self) -> usize {
        self.events.len()
    }

    pub(super) fn edited_targets(&self) -> Vec<(String, MemoryScope, MemoryId, String)> {
        self.edits
            .iter()
            .map(|e| (e.ref_id.clone(), e.scope, e.target, e.expected_hash.clone()))
            .collect()
    }

    pub(super) fn drop_edits_for(&mut self, targets: &BTreeSet<MemoryId>) -> usize {
        let before = self.edits.len();
        self.edits.retain(|e| !targets.contains(&e.target));
        before - self.edits.len()
    }

    fn alloc_draft_id(&mut self, prefix: &str) -> String {
        self.next_draft += 1;
        format!("{prefix}_{}", self.next_draft)
    }

    pub(super) fn apply_edit(
        &mut self,
        known: &KnownRef,
        snapshot: &MaintenanceNoteSnapshot,
        args: EditMemoryArgs,
    ) -> Result<String, String> {
        let existing_index = self.edits.iter().position(|e| e.target == snapshot.id);
        if existing_index.is_none() && self.mutation_count() >= MAX_MEMORY_MUTATIONS {
            return Err(format!(
                "maximum {MAX_MEMORY_MUTATIONS} memory changes per turn reached; skip creating or editing additional notes"
            ));
        }
        let (mut body, mut category, mut tags, mut importance, mut mode, mut basis) =
            if let Some(idx) = existing_index {
                let current = &self.edits[idx];
                (
                    current.body.clone(),
                    current.category.clone(),
                    current.tags.clone(),
                    current.importance,
                    current.mode,
                    current.basis.clone(),
                )
            } else {
                (
                    snapshot.body.clone(),
                    snapshot.category.clone(),
                    snapshot.tags.clone(),
                    snapshot.importance,
                    EditMode::Update,
                    String::new(),
                )
            };
        let initial_body = body.clone();
        let initial_category = category.clone();
        let initial_tags = tags.clone();
        let initial_importance = importance;
        let initial_mode = mode;

        if let Some(new_body) = args.body {
            if new_body.trim().is_empty() {
                return Err(
                    "body cannot be empty; omit body when using append_bullets or replace_text"
                        .into(),
                );
            }
            body = new_body.replace("\r\n", "\n");
        }
        for patch in args.replace_text {
            if patch.old.is_empty() {
                return Err("replace_text.old cannot be empty".into());
            }
            let count = body.matches(&patch.old).count();
            if count == 0 {
                return Err(format!(
                    "replace_text.old did not match the current note body of ref_id \"{}\". Call read_memory first and copy an exact unique snippet. Missing snippet: {:?}",
                    known.ref_id,
                    truncate_chars(&patch.old, 120)
                ));
            }
            if count > 1 {
                return Err(format!(
                    "replace_text.old matched {count} places in ref_id \"{}\"; include more surrounding text so it matches uniquely",
                    known.ref_id
                ));
            }
            body = body.replacen(&patch.old, &patch.new, 1);
        }
        if !args.append_bullets.is_empty() {
            let mut lines = Vec::new();
            for bullet in args.append_bullets {
                let trimmed = bullet.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
                    lines.push(trimmed.to_owned());
                } else {
                    lines.push(format!("- {trimmed}"));
                }
            }
            if !lines.is_empty() {
                if !body.ends_with('\n') && !body.is_empty() {
                    body.push('\n');
                }
                for line in lines {
                    body.push_str(&line);
                    body.push('\n');
                }
            }
        }
        if let Some(new_title) = args.title {
            let title = clean_title(&new_title, MAX_TITLE_CHARS)?;
            body = replace_h1_title(&body, &title);
        }
        if body.trim().is_empty() || body.len() > MAX_BODY_BYTES {
            return Err("resulting note body is empty or exceeds 64 KiB".into());
        }
        if let Some(new_category) = args.category {
            category = normalize_category(&new_category);
        }
        if let Some(full_tags) = args.tags {
            tags = normalize_tags(full_tags);
        }
        if !args.add_tags.is_empty() {
            for tag in normalize_tags(args.add_tags) {
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
        }
        if !args.remove_tags.is_empty() {
            let drop_set: BTreeSet<String> = normalize_tags(args.remove_tags).into_iter().collect();
            tags.retain(|tag| !drop_set.contains(tag));
        }
        tags.truncate(MAX_TAGS);
        if let Some(imp) = args.importance
            && (1..=5).contains(&imp)
        {
            importance = imp;
        }
        if let Some(new_mode) = args.mode {
            mode = new_mode;
        }
        if let Some(kind) = aura_secret_scanner::detect_text(&body) {
            return Err(format!(
                "note body contains secret material ({kind}); remove the secret and retry this edit_memory call"
            ));
        }
        let changed = body != initial_body
            || category != initial_category
            || tags != initial_tags
            || importance != initial_importance
            || mode != initial_mode;
        if !changed {
            return Err(format!(
                "edit_memory for ref_id \"{}\" produced no change; supply append_bullets, replace_text, add_tags/remove_tags, title, category, or importance",
                known.ref_id
            ));
        }
        let summary_input = args.summary.or(args.aura_purpose);
        let derived_basis = derive_basis(summary_input.as_deref(), &body, "更新已有记忆");
        if basis.is_empty() || summary_input.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            basis = derived_basis;
        }
        if let Some(kind) = aura_secret_scanner::detect_text(&basis) {
            return Err(format!(
                "summary contains secret material ({kind}); remove the secret and retry"
            ));
        }

        if let Some(idx) = existing_index {
            let entry = &mut self.edits[idx];
            entry.category = category;
            entry.body = body;
            entry.tags = tags;
            entry.importance = importance;
            entry.mode = mode;
            entry.basis = basis;
            Ok(entry.draft_id.clone())
        } else {
            let draft_id = self.alloc_draft_id("edit");
            self.edits.push(StagedEdit {
                draft_id: draft_id.clone(),
                ref_id: known.ref_id.clone(),
                scope: known.scope,
                target: snapshot.id,
                expected_hash: snapshot.hash.clone(),
                original_path: snapshot.path.clone(),
                mode,
                category,
                body,
                tags,
                importance,
                basis,
            });
            Ok(draft_id)
        }
    }

    pub(super) fn apply_create(&mut self, args: CreateMemoryArgs) -> Result<String, String> {
        if self.mutation_count() >= MAX_MEMORY_MUTATIONS {
            return Err(format!(
                "maximum {MAX_MEMORY_MUTATIONS} memory changes per turn reached; combine related points or omit lower-value notes"
            ));
        }
        let title = clean_title(&args.title, MAX_TITLE_CHARS)?;
        let category = normalize_category(&args.category);
        let raw_body = args.body.replace("\r\n", "\n");
        if raw_body.trim().is_empty() {
            return Err("body cannot be empty".into());
        }
        let body = if raw_body.trim_start().starts_with("# ") {
            raw_body
        } else {
            format!("# {title}\n\n{}\n", raw_body.trim())
        };
        if body.len() > MAX_BODY_BYTES {
            return Err("note body exceeds 64 KiB; shorten it".into());
        }
        if let Some(kind) = aura_secret_scanner::detect_text(&body) {
            return Err(format!(
                "note body contains secret material ({kind}); remove the secret and retry this create_memory call"
            ));
        }
        let scope = args.scope.unwrap_or(MemoryScope::Project);
        let tags = normalize_tags(args.tags);
        let importance = args.importance.filter(|v| (1..=5).contains(v)).unwrap_or(3);
        let basis = derive_basis(args.summary.or(args.aura_purpose).as_deref(), &body, &title);
        if let Some(kind) = aura_secret_scanner::detect_text(&basis) {
            return Err(format!(
                "summary contains secret material ({kind}); remove the secret and retry"
            ));
        }
        let path = derive_note_path(&category, &title, &body)?;
        let draft_id = self.alloc_draft_id("create");
        self.creates.push(StagedCreate { scope, path, category, body, tags, importance, basis });
        Ok(draft_id)
    }

    pub(super) fn apply_event(&mut self, args: RecordEventArgs) -> Result<String, String> {
        if self.event_count() >= MAX_EVENTS {
            return Err(format!(
                "maximum {MAX_EVENTS} events per turn reached; keep only major milestones"
            ));
        }
        let title = clean_title(&args.title, MAX_EVENT_TITLE_CHARS)?;
        let summary = args.summary.trim().to_owned();
        if summary.is_empty() || summary.len() > 8_000 {
            return Err("event summary must be non-empty and under 8000 bytes".into());
        }
        if let Some(kind) = aura_secret_scanner::detect_text(&title)
            .or_else(|| aura_secret_scanner::detect_text(&summary))
        {
            return Err(format!(
                "event contains secret material ({kind}); remove the secret and retry"
            ));
        }
        let draft_id = self.alloc_draft_id("event");
        self.events.push(StagedEvent { title, summary });
        Ok(draft_id)
    }

    pub(super) fn into_output(self) -> MemoryMaintenanceOutput {
        let mut candidates = Vec::with_capacity(self.edits.len() + self.creates.len());
        for edit in self.edits {
            let content = MemoryCandidateContent {
                category: edit.category.clone(),
                body: edit.body,
                basis: edit.basis,
                structured_evidence: None,
                tags: edit.tags,
                confidence: None,
                importance: Some(edit.importance),
            };
            match edit.mode {
                EditMode::Update => candidates.push(MemoryCandidate::Update {
                    scope: edit.scope,
                    target: edit.target,
                    expected_hash: edit.expected_hash,
                    content,
                }),
                EditMode::Supersede | EditMode::Conflict => {
                    let title = extract_h1_title(&content.body).unwrap_or("updated-note");
                    let path = derive_note_path(&edit.category, title, &content.body)
                        .or_else(|_| WorkspacePath::parse(&edit.original_path))
                        .unwrap_or_else(|_| {
                            WorkspacePath::parse("project/note.md").expect("valid fallback path")
                        });
                    candidates.push(if edit.mode == EditMode::Supersede {
                        MemoryCandidate::Supersede {
                            scope: edit.scope,
                            target: edit.target,
                            expected_hash: edit.expected_hash,
                            path,
                            content,
                        }
                    } else {
                        MemoryCandidate::Conflict {
                            scope: edit.scope,
                            target: edit.target,
                            expected_hash: edit.expected_hash,
                            path,
                            content,
                        }
                    });
                }
            }
        }
        for create in self.creates {
            candidates.push(MemoryCandidate::Create {
                scope: create.scope,
                path: create.path,
                content: MemoryCandidateContent {
                    category: create.category,
                    body: create.body,
                    basis: create.basis,
                    structured_evidence: None,
                    tags: create.tags,
                    confidence: Some(0.9),
                    importance: Some(create.importance),
                },
            });
        }
        let events = self
            .events
            .into_iter()
            .map(|event| MemoryEventCandidate {
                basis: event.summary.clone(),
                title: event.title,
                summary: event.summary,
            })
            .collect();
        MemoryMaintenanceOutput {
            schema_version: MEMORY_MAINTENANCE_OUTPUT_VERSION,
            candidates,
            events,
        }
    }
}

fn clean_title(raw: &str, max_chars: usize) -> Result<String, String> {
    let title = raw.trim();
    if title.is_empty() || title.contains(['\r', '\n']) {
        return Err("title must be non-empty and single-line".into());
    }
    if title.chars().count() > max_chars {
        return Err(format!("title exceeds {max_chars} characters"));
    }
    Ok(title.to_owned())
}

fn extract_h1_title(body: &str) -> Option<&str> {
    body.lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .filter(|s| !s.is_empty())
}

fn replace_h1_title(body: &str, title: &str) -> String {
    let mut replaced = false;
    let mut out = String::with_capacity(body.len() + title.len() + 4);
    for line in body.split_inclusive('\n') {
        if !replaced && line.trim_start().starts_with("# ") {
            out.push_str("# ");
            out.push_str(title);
            if line.ends_with('\n') {
                out.push('\n');
            }
            replaced = true;
        } else {
            out.push_str(line);
        }
    }
    if !replaced {
        return format!("# {title}\n\n{}", body.trim_start());
    }
    out
}

fn normalize_category(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if ALLOWED_CATEGORIES.contains(&out) || (!out.is_empty() && out.len() <= 64) {
        out.to_owned()
    } else {
        "project".to_owned()
    }
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in tags {
        let tag = raw.trim().to_owned();
        if tag.is_empty() || tag.len() > 64 || tag.contains(['\r', '\n']) {
            continue;
        }
        if !out.contains(&tag) {
            out.push(tag);
        }
        if out.len() == MAX_TAGS {
            break;
        }
    }
    out
}

fn derive_basis(summary: Option<&str>, body: &str, fallback: &str) -> String {
    if let Some(text) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        return truncate_chars(text, MAX_BASIS_CHARS);
    }
    let candidate = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("# "))
        .map(|line| {
            line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line).trim()
        })
        .filter(|line| !line.is_empty())
        .unwrap_or(fallback);
    truncate_chars(candidate, MAX_BASIS_CHARS)
}

fn derive_note_path(category: &str, title: &str, body: &str) -> Result<WorkspacePath, String> {
    let mut slug = String::new();
    let mut chars_written = 0usize;
    for ch in title.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
                chars_written += 1;
            }
        } else if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            chars_written += 1;
        } else if ch.is_alphanumeric() {
            slug.push(ch);
            chars_written += 1;
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
            chars_written += 1;
        }
        if chars_written >= 32 {
            break;
        }
    }
    let slug = slug.trim_matches(['-', '.']);
    let lower_ascii = slug.to_ascii_lowercase();
    let reserved = matches!(
        lower_ascii.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    let leaf = if !reserved && slug.chars().count() >= 2 {
        slug.to_owned()
    } else {
        let digest = blake3::hash(format!("{title}\n{body}").as_bytes()).to_hex();
        let short = &digest.as_str()[..8];
        if slug.is_empty() || reserved {
            format!("note-{short}")
        } else {
            format!("{slug}-{short}")
        }
    };
    if let Ok(path) = WorkspacePath::parse(format!("{category}/{leaf}.md")) {
        return Ok(path);
    }
    let digest = blake3::hash(format!("{title}\n{body}").as_bytes()).to_hex();
    WorkspacePath::parse(format!("{category}/note-{}.md", &digest.as_str()[..8]))
        .map_err(|_| "failed to derive valid note path".to_owned())
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut iter = text.chars();
    let head: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() { format!("{head}…") } else { head }
}

#[cfg(test)]
mod tests;
