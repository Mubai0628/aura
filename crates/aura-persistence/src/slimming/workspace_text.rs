//! Retire the workspace FTS content while keeping its schema readable by older builds.
use rusqlite::Connection;

pub(super) struct Cleanup {
    full_text: bool,
    rowid_map: bool,
}

impl Cleanup {
    pub(super) fn detect(db: &Connection) -> rusqlite::Result<Self> {
        let exists = |name: &str| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",
                [name],
                |row| row.get::<_, bool>(0),
            )
        };
        let full_text = exists("workspace_content_fts")?
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM workspace_content_fts_content)
                     OR EXISTS(SELECT 1 FROM workspace_content_fts_idx)",
                [],
                |row| row.get::<_, bool>(0),
            )?;
        let rowid_map = exists("workspace_content_index")?
            && db.query_row("SELECT EXISTS(SELECT 1 FROM workspace_content_index)", [], |row| {
                row.get::<_, bool>(0)
            })?;
        Ok(Self { full_text, rowid_map })
    }

    pub(super) fn needed(&self) -> bool {
        self.full_text || self.rowid_map
    }

    pub(super) fn sql(&self) -> String {
        let mut sql = String::from("BEGIN IMMEDIATE;\n");
        if self.full_text {
            // A virtual-table DELETE leaves FTS5 tombstones. Rebuild against its
            // now empty content to release the segments through the FTS5 API.
            sql.push_str(
                "DELETE FROM workspace_content_fts;
                 INSERT INTO workspace_content_fts(workspace_content_fts) VALUES('rebuild');\n",
            );
        }
        if self.rowid_map {
            // Older catalog writers treat every map row as a live, non-null rowid.
            // With the text gone there is no safe pointer or reindex mark to keep.
            sql.push_str("DELETE FROM workspace_content_index;\n");
        }
        sql.push_str("COMMIT;");
        sql
    }
}
