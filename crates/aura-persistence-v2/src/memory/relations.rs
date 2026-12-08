use super::MemoryIndex;
use aura_domain_common::MemoryId;
use aura_memory_domain::MemoryStatus;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Row, params};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DanglingRelation {
    pub source_path: String,
    pub target: String,
    pub relation: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PartnerKind {
    Conflict,
    Replacement,
}

#[derive(Clone, Debug)]
pub struct RelatedNote {
    pub kind: PartnerKind,
    pub id: MemoryId,
    pub path: String,
    pub title: String,
    pub version: String,
    pub status: MemoryStatus,
}

impl MemoryIndex {
    pub fn dangling_relations(&self) -> StoreResult<Vec<DanglingRelation>> {
        let mut statement = self.connection.prepare(
            "SELECT l.source_path,l.target_id,l.relation FROM memory_links l
             JOIN memory_entries s ON s.relative_path=l.source_path AND s.valid=1
             WHERE l.relation<>'wikilink' AND NOT EXISTS (
               SELECT 1 FROM memory_entries t WHERE t.memory_id=l.target_id AND t.valid=1
             )
             ORDER BY l.source_path,l.relation,l.target_id",
        )?;
        Ok(statement
            .query_map([], |row| {
                Ok(DanglingRelation {
                    source_path: row.get(0)?,
                    target: row.get(1)?,
                    relation: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub fn related_notes(
        &self,
        path: &str,
        id: MemoryId,
        include_inactive: bool,
    ) -> StoreResult<Vec<RelatedNote>> {
        let mut statement = self.connection.prepare(
            "WITH candidates(path,kind) AS (
               SELECT t.relative_path,'conflicts' FROM memory_links l
                 JOIN memory_entries t ON t.memory_id=l.target_id AND t.valid=1
                 WHERE l.source_path=?1 AND l.relation='conflicts'
               UNION
               SELECT l.source_path,l.relation FROM memory_links l
                 WHERE l.target_id=?2 AND (l.relation='conflicts' OR (?3 AND l.relation='supersedes'))
             )
             SELECT t.memory_id,t.relative_path,t.title,t.content_hash,t.status,c.kind
             FROM candidates c JOIN memory_entries t ON t.relative_path=c.path
             WHERE t.valid=1 AND (?3 OR t.status NOT IN ('forgotten','archived','superseded'))
             ORDER BY t.relative_path,c.kind",
        )?;
        let mut rows = statement.query(params![path, id.to_string(), include_inactive])?;
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            let kind = if row.get::<_, String>(5)? == "conflicts" {
                PartnerKind::Conflict
            } else {
                PartnerKind::Replacement
            };
            notes.push(read_related(row, kind)?);
        }
        Ok(notes)
    }

    pub fn replacement_notes(&self, id: MemoryId) -> StoreResult<Vec<RelatedNote>> {
        let mut statement = self.connection.prepare(
            "SELECT t.memory_id,t.relative_path,t.title,t.content_hash,t.status
             FROM memory_links l JOIN memory_entries t ON t.relative_path=l.source_path
             WHERE l.target_id=?1 AND l.relation='supersedes' AND t.valid=1
             ORDER BY t.relative_path",
        )?;
        let mut rows = statement.query([id.to_string()])?;
        let mut notes = Vec::new();
        while let Some(row) = rows.next()? {
            notes.push(read_related(row, PartnerKind::Replacement)?);
        }
        Ok(notes)
    }
}

fn read_related(row: &Row<'_>, kind: PartnerKind) -> StoreResult<RelatedNote> {
    Ok(RelatedNote {
        kind,
        id: row
            .get::<_, String>(0)?
            .parse()
            .map_err(|_| Error::Invalid("memory index partner ID"))?,
        path: row.get(1)?,
        title: row.get(2)?,
        version: row.get(3)?,
        status: serde_json::from_value(serde_json::Value::String(row.get(4)?))?,
    })
}
