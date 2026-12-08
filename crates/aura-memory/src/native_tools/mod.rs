mod rank;
mod references;
mod retrieval;
pub(crate) mod similar;
#[cfg(test)]
mod tests;
mod write;

use crate::*;
use aura_domain_common::{SessionId, WorkspaceId};
use references::Seen;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub(crate) use references::References;

impl MemoryService {
    pub fn tool_scope_for_session(
        &self,
        action: &str,
        input: &Value,
        workspace: &MemoryWorkspace,
        session: SessionId,
    ) -> MemoryResult<MemoryScope> {
        match action {
            "memory.read" => match decode::<NativeMemoryReadInput>(input)?.target {
                NativeMemorySelector::Reference { reference } => {
                    let seen = self.references.resolve(session, &reference)?;
                    match seen.subject {
                        GraphNodeId::Global { .. } => Ok(MemoryScope::Global),
                        GraphNodeId::Project { workspace_id, .. }
                            if workspace_id == workspace.workspace_id =>
                        {
                            Ok(MemoryScope::Project)
                        }
                        _ => Err(MemoryError::NotFound),
                    }
                }
                NativeMemorySelector::Searchable(target) => self.selector_scope(&target, workspace),
            },
            "memory.create" | "memory.update" | "memory.forget" | "memory.delete"
            | "memory.archive" => Ok(scope(input.get("scope")).0),
            _ => self.tool_scope(action, input, workspace),
        }
    }

    /// The shown title of the note a session's number stands for.
    pub fn memory_number_title(
        &self,
        vault: &Vault,
        session: SessionId,
        reference: &str,
    ) -> MemoryResult<String> {
        let subject = self.references.resolve(session, reference)?;
        let note = vault.read_id(subject.id_in(vault.scope())?)?;
        Ok(crate::shown_title(&note.note))
    }

    pub fn invoke_native(
        &self,
        action: &str,
        input: &Value,
        workspace: &MemoryWorkspace,
        actor: &WriteActor,
    ) -> MemoryResult<Value> {
        let session = actor
            .session_id
            .ok_or(MemoryError::Invalid("memory tool requires an active conversation"))?;
        let used = self.tool_scope_for_session(action, input, workspace, session)?;
        let vault = self.vault(used, workspace)?;
        match action {
            "memory.create" => {
                let args: NativeMemoryCreateInput = decode(input)?;
                encode(&write::create(
                    self,
                    &vault,
                    session,
                    actor,
                    args,
                    scope(input.get("scope")).1,
                )?)
            }
            "memory.update" => {
                let args: NativeMemoryUpdateInput = decode(input)?;
                encode(&write::update(
                    self,
                    &vault,
                    session,
                    actor,
                    args,
                    scope(input.get("scope")).1,
                )?)
            }
            "memory.forget" | "memory.delete" | "memory.archive" => {
                let args: NativeMemoryTargets = decode(input)?;
                let edit = match action {
                    "memory.forget" => write::Mutation::Status(MemoryStatus::Forgotten),
                    "memory.archive" => write::Mutation::Status(MemoryStatus::Archived),
                    _ => write::Mutation::Delete,
                };
                encode(&write::targets(
                    self,
                    &vault,
                    session,
                    actor,
                    args,
                    edit,
                    scope(input.get("scope")).1,
                )?)
            }
            "memory.read" => {
                let note = match decode::<NativeMemoryReadInput>(input)?.target {
                    NativeMemorySelector::Reference { reference } => vault.read_id(
                        self.references.resolve(session, &reference)?.id_in(vault.scope())?,
                    )?,
                    NativeMemorySelector::Searchable(MemorySelector::Id { id }) => {
                        vault.read_id(id)?
                    }
                    NativeMemorySelector::Searchable(MemorySelector::Path { path, .. }) => {
                        vault.read_path(&path)?
                    }
                };
                let id = note.note.metadata.id;
                let shown = encode(&self.show(session, vault.scope(), note)?)?;
                self.record_direct_memory(vault.scope(), &[id]);
                Ok(shown)
            }
            "memory.search" | "memory.list_recent" => {
                let mut value = if action == "memory.search"
                    && let Some(tag) =
                        input["query"].as_str().and_then(|q| q.trim().strip_prefix("tag:"))
                {
                    encode(&retrieval::tagged(&vault, &decode(input)?, tag.trim())?)?
                } else {
                    self.invoke(action, input, workspace, actor)?
                };
                if value["withheld_for_credentials"].as_u64().is_some_and(|count| count > 0) {
                    value["notice"] = Value::String("Notes that may contain credentials were withheld. Ask the user to inspect them in Memory settings.".into());
                }
                self.annotate_search(
                    &vault,
                    workspace,
                    session,
                    action == "memory.search",
                    &mut value,
                )?;
                Ok(value)
            }
            _ => self.invoke(action, input, workspace, actor),
        }
    }

    fn show(
        &self,
        session: SessionId,
        scope: VaultScope,
        read: MemoryRead,
    ) -> MemoryResult<MemoryShownNote> {
        if !safe_read(&read)? {
            return Err(MemoryError::Invalid(
                "stored note may contain a credential; inspect it in Memory settings",
            ));
        }
        let [reference] = self
            .references
            .show(session, &[Seen::new(scope, read.note.metadata.id, read.hash.clone())])?
            .try_into()
            .expect("one displayed note");
        Ok(MemoryShownNote { reference, read })
    }

    pub fn recall_references(
        &self,
        session: SessionId,
        workspace: WorkspaceId,
        notes: &[recall::RecallHit],
    ) -> MemoryResult<Vec<String>> {
        self.references.preview(session, &recall_rows(workspace, notes))
    }

    pub fn publish_recall_references(
        &self,
        session: SessionId,
        workspace: WorkspaceId,
        notes: &[recall::RecallHit],
        expected: &[String],
    ) -> MemoryResult<()> {
        let rows = recall_rows(workspace, notes);
        self.references.publish(session, &rows, expected)?;
        let mut global = Vec::new();
        let mut project = Vec::new();
        for note in notes.iter().filter(|note| !note.associated) {
            match note.note.scope {
                MemoryScope::Global => global.push(note.note.metadata.id),
                MemoryScope::Project => project.push(note.note.metadata.id),
            }
        }
        self.record_direct_memory(VaultScope::Global, &global);
        self.record_direct_memory(VaultScope::Project { workspace_id: workspace }, &project);
        Ok(())
    }
}

fn recall_rows(workspace: WorkspaceId, notes: &[recall::RecallHit]) -> Vec<Seen> {
    notes
        .iter()
        .map(|hit| {
            let scope = match hit.note.scope {
                MemoryScope::Global => VaultScope::Global,
                MemoryScope::Project => VaultScope::Project { workspace_id: workspace },
            };
            Seen::new(scope, hit.note.metadata.id, hit.note.hash.clone())
        })
        .collect()
}

fn safe_read(read: &MemoryRead) -> MemoryResult<bool> {
    let text =
        serde_json::to_string(read).map_err(|_| MemoryError::Invalid("memory tool output"))?;
    Ok(aura_secret_scanner::detect_text(&read.note.body).is_none()
        && aura_secret_scanner::detect_text(read.path.as_str()).is_none()
        && aura_secret_scanner::detect_text(&text).is_none())
}

fn scope(value: Option<&Value>) -> (MemoryScope, bool) {
    match value.and_then(Value::as_str) {
        Some("global") => (MemoryScope::Global, false),
        None if value.is_none_or(Value::is_null) => (MemoryScope::Project, false),
        Some("project") => (MemoryScope::Project, false),
        _ => (MemoryScope::Project, true),
    }
}

fn decode<T: DeserializeOwned>(value: &Value) -> MemoryResult<T> {
    serde_json::from_value(value.clone()).map_err(|_| MemoryError::Invalid("memory tool input"))
}

fn encode(value: &impl Serialize) -> MemoryResult<Value> {
    serde_json::to_value(value).map_err(|_| MemoryError::Invalid("memory tool output"))
}
