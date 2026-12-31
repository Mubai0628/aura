//! Field-specific candidate selection over the existing Vault index.
//! The caller verifies the actual revision and every requested field before counting a hit.
use super::MemoryIndex;
use aura_memory_domain::{MemoryFieldQuery, MemorySearchField as Field, matches_memory_filename};
use aura_persistence_core::{PersistenceCoreError, StoreResult};
use rusqlite::{params_from_iter, types::Value};

impl MemoryIndex {
    /// Stop after enough verified matches, never after a fixed window of approximate candidates.
    pub fn visit_field_candidates(
        &self,
        query: &MemoryFieldQuery,
        mut visit: impl FnMut(String, String) -> bool,
    ) -> StoreResult<()> {
        let status = serde_json::to_value(query.status)?;
        let mut args: Vec<Value> =
            vec![status.as_str().map(str::to_owned).into(), query.category.clone().into()];
        let text = query.query.trim();
        let mut conditions = vec![condition(&query.fields, text, &mut args)?];
        if let Some(subject) = &query.subject {
            conditions.push(condition(&subject.fields, subject.query.trim(), &mut args)?);
        }
        let sql = format!(
            "SELECT e.relative_path,e.content_hash FROM memory_entries e
             WHERE e.valid=1 AND ((?1 IS NULL AND e.status IN ('active','conflicted')) OR e.status=?1)
             AND (?2 IS NULL OR e.category=?2) AND ({})
             ORDER BY e.updated_at DESC,e.relative_path",
            conditions.join(") AND (")
        );
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query(params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let name = path.rsplit('/').next().unwrap_or_default();
            let excludes_name = |fields: &[Field], value: &str| {
                fields == [Field::Filename] && !matches_memory_filename(name, value.trim())
            };
            if excludes_name(&query.fields, text)
                || query.subject.as_ref().is_some_and(|s| excludes_name(&s.fields, &s.query))
            {
                continue;
            }
            if !visit(path, row.get(1)?) {
                break;
            }
        }
        Ok(())
    }
}

// Put each independent OR expression in parentheses. Both conditions must hold on
// the same indexed row before the caller opens and verifies its current revision.
fn condition(fields: &[Field], text: &str, args: &mut Vec<Value>) -> StoreResult<String> {
    let mut clauses = Vec::new();
    let mut bind = |value: String| {
        args.push(value.into());
        format!("?{}", args.len())
    };
    for field in fields {
        let predicate = match field {
            Field::Body | Field::Title => {
                let name = if *field == Field::Body { "body" } else { "title" };
                // An FTS expression is only a prefilter. Short pairs in particular
                // share a column with paths and other fields, so verify the named column.
                let mut indexed = Vec::new();
                let mut checks = Vec::new();
                for part in text.split_whitespace() {
                    let n = part.chars().count();
                    if n >= 3 {
                        indexed.push(format!(r#"{name}:"{}""#, part.replace('"', "\"\"")));
                    } else if n == 2 && part.chars().all(char::is_alphanumeric) {
                        indexed.push(format!(r#"short_terms:"_{}""#, part.to_lowercase()));
                    }
                    if n < 3
                        && part.chars().all(|c| {
                            c.is_ascii()
                                || !c.is_alphabetic()
                                || (!c.is_lowercase() && !c.is_uppercase())
                        })
                    {
                        let term = bind(part.to_ascii_lowercase());
                        checks.push(format!("instr(lower({name}),{term})>0"));
                    }
                }
                if !indexed.is_empty() {
                    checks.insert(0, format!("memory_fts MATCH {}", bind(indexed.join(" AND "))));
                }
                if checks.is_empty() {
                    // SQLite's built-in lower() is ASCII-only.
                    "1".to_owned()
                } else {
                    format!(
                        "e.fts_id IN (SELECT rowid FROM memory_fts WHERE {})",
                        checks.join(" AND ")
                    )
                }
            }
            Field::Filename => {
                if text.to_lowercase() == text.to_ascii_lowercase()
                    && text.to_uppercase() == text.to_ascii_uppercase()
                {
                    format!("instr(lower(e.relative_path),{})>0", bind(text.to_ascii_lowercase()))
                } else {
                    "1".to_owned()
                }
            }
            Field::Tag => format!(
                "EXISTS (SELECT 1 FROM json_each(e.metadata_json,'$.tags') WHERE value={})",
                bind(text.into())
            ),
            Field::CreatedAt | Field::UpdatedAt | Field::LastConfirmedAt => {
                let name = match field {
                    Field::CreatedAt => "created_at",
                    Field::UpdatedAt => "updated_at",
                    _ => "last_confirmed_at",
                };
                let date = bind(text.into());
                format!("substr(json_extract(e.metadata_json,'$.{name}'),1,length({date}))={date}")
            }
        };
        clauses.push(predicate);
    }
    if clauses.is_empty() || text.is_empty() {
        return Err(PersistenceCoreError::Invalid("missing memory search fields or query"));
    }
    Ok(clauses.join(" OR "))
}
