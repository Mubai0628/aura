use super::{
    connection::RecallReader,
    pipeline::{safe, safe_tool_document, tool_search},
    verify::read_document,
};
use crate::{
    MemoryReplacementReference, MemoryResult, MemorySearch, MemorySearchToolHit,
    MemorySearchToolResult, MemoryStatus, Vault,
};
use aura_domain_common::MemoryId;

pub(crate) fn search(
    vault: &Vault,
    request: &MemorySearch,
) -> MemoryResult<MemorySearchToolResult> {
    let found = tool_search(vault, request)?;
    let mut hits = Vec::with_capacity(found.hits.len());
    let mut incomplete = found.incomplete;
    let mut withheld = found.withheld_revisions;
    let reader = found
        .hits
        .iter()
        .any(|hit| hit.note.metadata.status == MemoryStatus::Superseded)
        .then(|| RecallReader::open(vault))
        .transpose();
    let reader = match reader {
        Ok(reader) => reader,
        Err(_) => {
            incomplete = true;
            None
        }
    };
    for entry in found.hits {
        let hit = entry.note;
        let mut superseded_by = Vec::new();
        if hit.metadata.status == MemoryStatus::Superseded
            && let Some(reader) = &reader
            && replacements(vault, reader, hit.metadata.id, &mut superseded_by, &mut withheld)
                .is_err()
        {
            incomplete = true;
        }
        hits.push(MemorySearchToolHit {
            hit,
            semantic_similarity: entry.semantic_similarity,
            superseded_by,
        });
    }
    Ok(MemorySearchToolResult { hits, incomplete, withheld_for_credentials: withheld.len() as u32 })
}

fn replacements(
    vault: &Vault,
    reader: &RecallReader<'_>,
    id: MemoryId,
    output: &mut Vec<MemoryReplacementReference>,
    withheld: &mut std::collections::BTreeSet<String>,
) -> MemoryResult<()> {
    for partner in reader.replacement_notes(id)? {
        if let Some(note) = read_document(vault, &partner.path, Some(&partner.version), true)?
            && note.metadata.id == partner.id
            && note.metadata.status == partner.status
        {
            if !safe([&partner.title, &partner.path]) || !safe_tool_document(&note, &partner.path)?
            {
                withheld.insert(partner.version);
                continue;
            }
            output.push(MemoryReplacementReference {
                id: partner.id,
                path: partner.path,
                title: partner.title,
                version: partner.version,
                status: partner.status,
            });
        }
    }
    Ok(())
}
