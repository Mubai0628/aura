use crate::{MemoryDocument, MemoryHistory, UNTITLED_MEMORY_TITLE, Vault, recall};
use aura_domain_common::WorkspacePath;
use aura_secret_scanner::detect_text;

/// What the desktop calls a note. Storage, relationships and recall use the canonical title.
pub fn title(note: &MemoryDocument) -> String {
    let canonical = note.title();
    if detect_text(&canonical).is_some() {
        return "<含密钥的标题>".into();
    }
    // A sentence clipped for display must not hide a credential from the scanner.
    if detect_text(&note.body).is_some() {
        return canonical;
    }
    from_safe_body(note, &canonical)
}

pub(crate) fn from_safe_body(note: &MemoryDocument, canonical: &str) -> String {
    let title = note.display_title();
    if title != canonical && detect_text(&title).is_some() { canonical.to_owned() } else { title }
}

impl Vault {
    pub(crate) fn display_history_title(&self, event: &mut MemoryHistory) {
        let (Some(id), Ok(path)) = (event.id, WorkspacePath::parse(&event.path)) else {
            return;
        };
        // A title recorded at the time belongs to that revision alone. The placeholder names
        // nothing, so it gives way to what the same note is called now.
        let revision = event.after_hash.as_deref();
        let untitled = event.title == UNTITLED_MEMORY_TITLE;
        if revision.is_none() && !untitled {
            return;
        }
        if let Ok(Some((_, note))) =
            recall::read_current_document(self, &path, revision.filter(|_| !untitled))
            && note.metadata.id == id
        {
            event.title = title(&note);
        }
    }
}
