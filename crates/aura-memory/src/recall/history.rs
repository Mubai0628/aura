use super::{
    connection::RecallReader,
    pipeline::{safe, safe_tool_document},
    verify::read_document,
};
use crate::{MemoryReplacementReference, MemoryResult, Vault};
use aura_domain_common::MemoryId;

pub(crate) fn replacements(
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
