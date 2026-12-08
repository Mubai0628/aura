use super::MemoryIndex;
use aura_domain_common::{ArtifactId, MemoryId, WorkspacePath};
use aura_memory_domain::{
    MemoryDocument, MemoryMetadata, MemorySourceTimes, MemoryStatus, StructureState,
    StructuredEvidenceView, VaultScope,
};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct IndexedStructuredNote {
    pub vault_id: String,
    pub memory_id: MemoryId,
    pub scope: VaultScope,
    pub path: WorkspacePath,
    pub source_revision: String,
    pub source_generation: ArtifactId,
    pub status: MemoryStatus,
    pub evidence: StructuredEvidenceView,
    pub times: MemorySourceTimes,
    /// Names declared by old note metadata. These remain unresolved and local to this note.
    pub legacy_aliases: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct CachedStructure {
    pub(super) evidence: StructuredEvidenceView,
    legacy_aliases: Vec<String>,
}

pub(super) fn project(note: &MemoryDocument, scope: VaultScope) -> StoreResult<Option<String>> {
    let evidence = note.structured_evidence(scope);
    let legacy_aliases = note.metadata.legacy_aliases();
    if evidence.state == StructureState::Missing && legacy_aliases.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(&CachedStructure { evidence, legacy_aliases })?))
}

pub(super) fn vault_scope(connection: &Connection) -> StoreResult<VaultScope> {
    let (scope, workspace): (String, Option<String>) =
        connection.query_row("SELECT scope,workspace_id FROM memory_vaults", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    match (scope.as_str(), workspace) {
        ("global", None) => Ok(VaultScope::Global),
        ("project", Some(id)) => Ok(VaultScope::Project {
            workspace_id: id.parse().map_err(|_| Error::Invalid("memory Workspace ID"))?,
        }),
        _ => Err(Error::Invalid("Vault scope")),
    }
}

impl MemoryIndex {
    pub fn indexed_structure(
        &self,
        memory_id: MemoryId,
    ) -> StoreResult<Option<IndexedStructuredNote>> {
        let record = self
            .connection
            .query_row(
                "SELECT v.vault_id,v.source_generation,e.relative_path,e.content_hash,
                    e.metadata_json,e.unknown_fields,e.structured_json
             FROM memory_entries e CROSS JOIN memory_vaults v
             WHERE e.memory_id=?1 AND e.valid=1 AND e.status <> 'forgotten'",
                [memory_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((vault_id, generation, path, source_revision, metadata, unknown, structure)) =
            record
        else {
            return Ok(None);
        };
        let metadata: MemoryMetadata = serde_json::from_str(&metadata)?;
        let unknown: Vec<String> = serde_json::from_str(&unknown)?;
        let cached: CachedStructure =
            structure.as_deref().map(serde_json::from_str).transpose()?.unwrap_or_default();
        Ok(Some(IndexedStructuredNote {
            vault_id,
            memory_id,
            scope: vault_scope(&self.connection)?,
            path: WorkspacePath::parse(path).map_err(|_| Error::Invalid("indexed path"))?,
            source_revision,
            source_generation: generation
                .parse()
                .map_err(|_| Error::Invalid("cache generation"))?,
            status: metadata.status,
            evidence: cached.evidence,
            times: MemorySourceTimes::from_metadata(&metadata, &unknown),
            legacy_aliases: cached.legacy_aliases,
        }))
    }
}
