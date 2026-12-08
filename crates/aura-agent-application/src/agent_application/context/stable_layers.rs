use super::*;
use aura_memory::{MemoryScope, MemoryService, MemoryWorkspace, StandingContext};
use aura_personal_instructions::{PersonalInstructionsIssue, load};
use std::{fmt::Write, path::Path};

#[cfg(test)]
#[path = "stable_layers_timing.rs"]
mod tests;

pub(super) const PRIORITY: &str = "Resolve conflicts on the same matter in this order: the user's current request, personal instructions, workspace AGENTS.md (root and applicable subdirectories), then standing and recalled memory. When two of them disagree, follow only the earlier one; do not combine them or also follow the later one.";

pub(super) struct StableLayers {
    personal: Vec<ContextFragment>,
    standing: Vec<ContextFragment>,
}

impl StableLayers {
    pub(super) fn around(self, workspace: Vec<ContextFragment>) -> Vec<ContextFragment> {
        self.personal.into_iter().chain(workspace).chain(self.standing).collect()
    }

    fn failure(reason: &str, revision: Revision) -> Self {
        Self {
            personal: vec![personal_message(reason.to_owned(), revision, false)],
            standing: Vec::new(),
        }
    }
}

impl AgentApplication {
    pub(super) async fn stable_layers(
        &self,
        workspace_id: WorkspaceId,
        revision: Revision,
    ) -> StableLayers {
        let data_root = self.settings.paths().locations.data_root.clone();
        let execution = Arc::clone(&self.execution);
        tokio::task::spawn_blocking(move || {
            let workspace = execution.workspace.resolver(workspace_id).ok()
                .filter(|resolver| resolver.verify_root_identity().is_ok())
                .map(|resolver| MemoryWorkspace { workspace_id, root: resolver.canonical_root().to_path_buf() });
            load_layers(&data_root, execution.journal.memory(), workspace.as_ref(), revision)
        })
        .await
        .unwrap_or_else(|_| StableLayers::failure("Personal AGENTS.md was not loaded because the reader stopped. Tell the user to retry.", revision))
    }
}

fn load_layers(
    data_root: &Path,
    memory: &MemoryService,
    workspace: Option<&MemoryWorkspace>,
    revision: Revision,
) -> StableLayers {
    let personal = match load(data_root) {
        Ok(Some(document)) => Some(personal_message(document.normalized_content, revision, true)),
        Ok(None) => None,
        Err(error) => {
            let reason = match error.issue() {
                PersonalInstructionsIssue::TooLarge { limit_bytes } => format!(
                    "Personal AGENTS.md is larger than {limit_bytes} bytes and was not loaded. Ask the user to shorten it in Personal Instructions."
                ),
                PersonalInstructionsIssue::Secret { credential_kind } => format!(
                    "Personal AGENTS.md looks like it contains a {credential_kind} and was not sent. Ask the user to remove the credential."
                ),
                PersonalInstructionsIssue::Unreadable { reason } => format!(
                    "Personal AGENTS.md was not loaded because it could not be read ({reason}). Ask the user to check the file in Personal Instructions."
                ),
            };
            Some(personal_message(reason, revision, false))
        }
    };
    let standing = standing_fragment(memory.standing_for_context(workspace), revision);
    StableLayers {
        personal: personal.into_iter().collect(),
        standing: standing.into_iter().collect(),
    }
}

fn standing_fragment(context: StandingContext, revision: Revision) -> Option<ContextFragment> {
    let data_class = if context.notes.is_empty() {
        NetworkDataClass::PublicContent
    } else {
        NetworkDataClass::WorkspaceSource
    };
    let mut content = String::new();
    for entry in context.notes {
        let scope = scope_name(entry.scope);
        let note = entry.note;
        writeln!(content, "- {scope} {} | {}", note.path.as_str(), note.title)
            .expect("format to string");
        if let Some(body) = entry.body {
            if note.status == aura_memory::MemoryStatus::Conflicted {
                content.push_str("  This note has a recorded conflict.\n");
            }
            content.push_str(&body);
            content.push('\n');
        } else {
            content.push_str("  Read the note with memory.read if its contents are needed.\n");
        }
    }
    match context.withheld_credentials {
        0 => {}
        1 => content.push_str(
            "1 standing note was not sent because it may contain credentials. Ask the user to check Memory settings.\n",
        ),
        count => writeln!(
            content,
            "{count} standing notes were not sent because they may contain credentials. Ask the user to check Memory settings."
        ).expect("format to string"),
    }
    if context.over_limit > 0 {
        writeln!(
            content,
            "The standing-note limit left {} additional marked entries out of this step. The user can adjust them in Memory settings.",
            context.over_limit
        ).expect("format to string");
    }
    for failure in context.failures {
        let scope = scope_name(failure.scope);
        aura_core_base::append_core_log(
            "memory.standing_read_failed",
            serde_json::json!({"scope": scope, "kind": failure.kind.code()}),
        );
        writeln!(
            content,
            "Standing notes from the {scope} Vault could not be checked in this step. Ask the user to check its status in Memory settings."
        ).expect("format to string");
    }
    (!content.is_empty()).then(|| layer(STANDING_MEMORY_SOURCE, content, revision, data_class))
}

fn scope_name(scope: MemoryScope) -> &'static str {
    match scope {
        MemoryScope::Project => "project",
        MemoryScope::Global => "global",
    }
}

fn personal_message(content: String, revision: Revision, file: bool) -> ContextFragment {
    layer(
        PERSONAL_INSTRUCTIONS_SOURCE,
        content,
        revision,
        if file { NetworkDataClass::PersonalData } else { NetworkDataClass::PublicContent },
    )
}

fn layer(
    state_kind: &str,
    content: String,
    revision: Revision,
    data_class: NetworkDataClass,
) -> ContextFragment {
    ContextFragment {
        source_ref: ContextSourceRef::RuntimeState {
            state_kind: state_kind.into(),
            state_revision: revision,
        },
        source_kind: ModelEgressSourceKind::AuraCore,
        data_class,
        authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
        content,
    }
}
