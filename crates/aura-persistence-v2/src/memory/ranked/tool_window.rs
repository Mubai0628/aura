use super::{MemoryIndex, MemorySearch, QueryTerms, RankedCandidate, parse_candidates};
use aura_persistence_core::StoreResult;
use rusqlite::{params_from_iter, types::Value};

/// One verified SQLite revision's candidate row IDs and exact BM25 scores before passage scoring.
pub(in crate::memory) struct ToolWindow {
    revision: (i64, u64),
    query: String,
    category: Option<String>,
    include_inactive: bool,
    limit: usize,
    rows: Vec<(i64, f64)>,
}

impl MemoryIndex {
    pub fn ranked_tool_candidates(
        &self,
        request: &MemorySearch,
        terms: &QueryTerms,
        limit: usize,
    ) -> StoreResult<Vec<RankedCandidate>> {
        // The ordinary tool asks for at most 100 results with a fourfold candidate window.
        if terms.is_empty()
            || limit > 400
            || request.category.as_ref().is_some_and(|c| c.len() > 1024)
        {
            return self.ranked_candidates(request, terms, limit);
        }
        let query = terms.fts();
        let revision = self.read_revision()?;
        let cached = self.tool_window.borrow();
        if let Some(window) = cached.as_ref().filter(|w| {
            w.revision == revision
                && w.query == query
                && w.category == request.category
                && w.include_inactive == request.include_inactive
                && w.limit == limit
        }) {
            let hits = window.materialize(self, request, terms)?;
            if self.read_revision()? == revision {
                return Ok(hits);
            }
        }
        drop(cached);

        let mut rows = Vec::new();
        let hits = self.rank_current(request, terms, limit, Some(&mut rows))?;
        if !rows.is_empty() && self.read_revision()? == revision {
            self.tool_window.replace(Some(ToolWindow {
                revision,
                query,
                category: request.category.clone(),
                include_inactive: request.include_inactive,
                limit,
                rows,
            }));
        }
        Ok(hits)
    }
}

impl ToolWindow {
    fn materialize(
        &self,
        index: &MemoryIndex,
        request: &MemorySearch,
        terms: &QueryTerms,
    ) -> StoreResult<Vec<RankedCandidate>> {
        // Bind scores as SQLite REALs to preserve every BM25 bit. Reapply eligibility and passage
        // scoring (including time-based freshness) to the rows visible in this read snapshot.
        let bindings = std::iter::repeat_n("(?,?)", self.rows.len()).collect::<Vec<_>>().join(",");
        let sql = format!("WITH head(fts_id,score) AS (VALUES {bindings})
            SELECT e.relative_path,e.title,e.content_hash,e.body_hash,e.importance,e.confidence,e.recall_weight,
                e.updated_at,f.body,head.score,e.category,e.last_confirmed_at,e.unknown_fields
            FROM head CROSS JOIN memory_entries e ON e.fts_id=head.fts_id
                CROSS JOIN memory_fts f ON f.rowid=head.fts_id
            WHERE e.valid=1 AND (? OR e.status NOT IN ('forgotten','archived','superseded'))
                AND (? IS NULL OR e.category=?)
            ORDER BY head.score,head.fts_id");
        let parameters = self
            .rows
            .iter()
            .flat_map(|&(id, score)| [Value::Integer(id), Value::Real(score)])
            .chain([
                Value::from(request.include_inactive),
                Value::from(request.category.clone()),
                Value::from(request.category.clone()),
            ]);
        let mut stmt = index.connection.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(parameters))?;
        let mut hits = parse_candidates(&mut rows, terms, false, None)?.hits;
        hits.sort_by(RankedCandidate::by_relevance);
        Ok(hits)
    }
}
