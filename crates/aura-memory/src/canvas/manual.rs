use crate::{MemoryError, MemoryHistory, MemoryRead, MemoryResult, Vault};
use aura_domain_common::{MemoryId, UtcTimestamp, WorkspaceId, WorkspacePath};
use aura_fs_tools::vault::VaultChange;
use aura_persistence_v2::memory::IndexedFile;

const FOOTER: &str = "相关：";

pub(super) enum WikiTarget {
    Here,
    Global,
    Project(WorkspaceId),
}

pub(super) fn wiki_target(target: &str) -> Option<(WikiTarget, WorkspacePath)> {
    let target = target.split(['|', '#']).next()?;
    let (owner, path) = if let Some(path) = target.strip_prefix("global:") {
        (WikiTarget::Global, path)
    } else if let Some(target) = target.strip_prefix("project:") {
        let (id, path) = target.split_once(':')?;
        (WikiTarget::Project(id.parse().ok()?), path)
    } else {
        (WikiTarget::Here, target)
    };
    Some((owner, WorkspacePath::parse(path).ok()?))
}

pub(super) enum Edit {
    Applied { hash: String, changed: bool },
    Conflict(Box<MemoryRead>),
}

impl Vault {
    pub(super) fn edit_canvas_wiki(
        &self,
        id: MemoryId,
        expected: &str,
        target: &str,
        present: bool,
    ) -> MemoryResult<Edit> {
        if target.contains(['[', ']', '|', '#', '\r', '\n'])
            || aura_secret_scanner::detect_text(target).is_some()
        {
            return Err(MemoryError::Invalid("path cannot be represented as a wiki link"));
        }
        let mut state = self.lock();
        self.require_available()?;
        if state.recovery_required {
            return Err(MemoryError::RecoveryRequired);
        }
        let path = state.index.path_for_id(&id.to_string())?.ok_or(MemoryError::NotFound)?;
        let path =
            WorkspacePath::parse(path).map_err(|_| MemoryError::Invalid("wiki link note path"))?;
        let read = state.fs.read(&path)?;
        let text =
            std::str::from_utf8(&read.bytes).map_err(|_| MemoryError::Invalid("note UTF-8"))?;
        let previous = crate::parse(text)?;
        if previous.metadata.id != id
            || previous.metadata.scope != self.scope().scope()
            || previous.metadata.status == crate::MemoryStatus::Forgotten
        {
            return Err(MemoryError::NotFound);
        }
        if read.hash != expected {
            drop(state);
            return self.read_id(id).map(|note| Edit::Conflict(Box::new(note)));
        }
        let Some(replacement) = edit_line(text, target, present) else {
            return Ok(Edit::Applied { hash: read.hash, changed: false });
        };
        let note = crate::parse(&replacement)?;
        let hash = blake3::hash(replacement.as_bytes()).to_hex().to_string();
        let history = [MemoryHistory {
            id: Some(id),
            path: path.as_str().into(),
            action: if present { "wiki_link_added" } else { "wiki_link_removed" }.into(),
            actor: "user".into(),
            session_id: None,
            turn_id: None,
            before_hash: Some(read.hash.clone()),
            after_hash: Some(hash.clone()),
            title: note.title(),
            at: UtcTimestamp::now(),
            import_source: None,
        }];
        let before_recall_rev = Some(
            state
                .index
                .source_revision()
                .wrapping_add(self.recall_updates.load(std::sync::atomic::Ordering::Acquire)),
        );
        let old_hash = read.hash.clone();
        let change = VaultChange {
            path: path.clone(),
            expected_hash: Some(read.hash),
            bytes: Some(replacement.into_bytes()),
        };
        self.require_available()?;
        crate::journal::publish(&mut state, &[change], &history)?;
        let stamp = state
            .fs
            .read(&path)
            .ok()
            .filter(|read| read.hash == hash)
            .map(|read| crate::index::indexed_stamp(&read));
        crate::writer::refresh_cache(
            &mut state,
            &[IndexedFile {
                path: path.as_str().into(),
                hash: hash.clone(),
                note: Some(note),
                invalid_reason: None,
                stamp,
            }],
            &[],
            &history,
        );
        drop(state);
        self.rebind_vectors_for_metadata_edit(path.as_str(), &old_hash, &hash, before_recall_rev);
        Ok(Edit::Applied { hash, changed: true })
    }
}

fn targets(line: &str) -> Option<Vec<&str>> {
    let mut rest = line.strip_prefix(FOOTER)?.trim();
    let mut links = Vec::new();
    while !rest.is_empty() {
        let (target, next) = rest.strip_prefix("[[")?.split_once("]]")?;
        if target.is_empty() || target.contains("[[") {
            return None;
        }
        links.push(target);
        rest = next.trim_start();
    }
    (!links.is_empty()).then_some(links)
}

fn edit_line(text: &str, target: &str, present: bool) -> Option<String> {
    let last = text.trim_end_matches(['\r', '\n']);
    let start = last.rfind('\n').map_or(0, |at| at + 1);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let suffix = &text[last.len()..];
    let (prefix, mut links, suffix) = if let Some(links) = targets(&last[start..]) {
        let suffix = if !present && links.len() == 1 {
            suffix.strip_prefix("\r\n").or_else(|| suffix.strip_prefix('\n')).unwrap_or(suffix)
        } else {
            suffix
        };
        (text[..start].to_owned(), links, suffix)
    } else {
        if !present {
            return None;
        }
        let prefix = if text.ends_with('\n') { text.to_owned() } else { format!("{text}{eol}") };
        (prefix, Vec::new(), eol)
    };
    let position = links.iter().position(|item| *item == target);
    match (present, position) {
        (true, None) => links.push(target),
        (false, Some(position)) => {
            links.remove(position);
        }
        _ => return None,
    }
    let line = if links.is_empty() {
        String::new()
    } else {
        format!(
            "{FOOTER}{}",
            links.iter().map(|link| format!("[[{link}]]")).collect::<Vec<_>>().join(" ")
        )
    };
    Some(format!("{prefix}{line}{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_link_patch_preserves_raw_markdown_and_line_endings() {
        let original = "\u{feff}---\r\n# keep this\r\n---\r\n\r\n# Body\r\nRelated prose  \r\n\r\n";
        let added = edit_line(original, "global:note.md", true).expect("first link");
        assert_eq!(added, format!("{original}相关：[[global:note.md]]\r\n"));
        let both = edit_line(&added, "other.md", true).expect("second link");
        assert_eq!(both, format!("{original}相关：[[global:note.md]] [[other.md]]\r\n"));
        let one = edit_line(&both, "other.md", false).expect("remove second");
        assert_eq!(one, added);
        assert_eq!(edit_line(&one, "global:note.md", false).as_deref(), Some(original));
    }
}
