mod tool_window;
use super::{MemoryIndex, MemorySearch};
use crate::retrieval::QueryTerms;
use aura_domain_common::UtcTimestamp;
use aura_memory_domain::MemoryMetadata;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{OptionalExtension, Row, Rows, params};
pub(super) use tool_window::ToolWindow;

const RANKED: &str = "SELECT e.relative_path,e.title,e.content_hash,e.body_hash,
    e.importance,e.confidence,e.recall_weight,e.updated_at,f.body,f.rank,
    e.category,e.last_confirmed_at,e.unknown_fields
    FROM memory_fts f JOIN memory_entries e ON e.fts_id=f.rowid
    WHERE memory_fts MATCH ?3 AND e.valid=1
    AND (?1 OR e.status NOT IN ('forgotten','archived','superseded'))
    AND (?2 IS NULL OR e.category=?2)
    ORDER BY f.rank LIMIT ?4";
// The native rank sorter retains phrase positions for every match. Sort the same BM25
// scores with a bounded window of IDs, then load bodies only for the eligible top C.
const RANK_WINDOW: &str = "WITH head AS MATERIALIZED (
      SELECT rowid AS fts_id,bm25(memory_fts) AS score FROM memory_fts
      WHERE memory_fts MATCH ?3 ORDER BY score,fts_id LIMIT ?5
    ), selected AS MATERIALIZED (
      SELECT e.relative_path,e.title,e.content_hash,e.body_hash,
        e.importance,e.confidence,e.recall_weight,e.updated_at,head.fts_id,head.score,
        e.category,e.last_confirmed_at,e.unknown_fields
      FROM head JOIN memory_entries e ON e.fts_id=head.fts_id
      WHERE e.valid=1 AND (?1 OR e.status NOT IN ('forgotten','archived','superseded'))
        AND (?2 IS NULL OR e.category=?2)
      ORDER BY head.score,head.fts_id LIMIT ?4
    )
    SELECT s.relative_path,s.title,s.content_hash,s.body_hash,
      s.importance,s.confidence,s.recall_weight,s.updated_at,f.body,s.score,
      s.category,s.last_confirmed_at,s.unknown_fields,counts.n,s.fts_id
    FROM (SELECT count(*) AS n FROM head) counts
    LEFT JOIN selected s ON true LEFT JOIN memory_fts f ON f.rowid=s.fts_id
    ORDER BY s.score,s.fts_id";
// Walking the time index stops at the limit without a temporary sort.
const RECENT: &str = "SELECT relative_path,title,content_hash,body_hash,
    importance,confidence,recall_weight,updated_at,'',0.0,category,last_confirmed_at,unknown_fields
    FROM memory_entries INDEXED BY memory_entries_updated_at
    WHERE valid=1 AND (?1 OR status NOT IN ('forgotten','archived','superseded'))
    AND (?2 IS NULL OR category=?2)
    ORDER BY updated_at DESC,relative_path LIMIT ?3";

#[derive(Clone, Debug)]
pub struct RankedCandidate {
    pub path: String,
    pub title: String,
    pub hash: String,
    pub body_hash: String,
    pub excerpt: String,
    pub score: f64,
    pub updated_at: UtcTimestamp,
}

impl RankedCandidate {
    pub fn by_relevance(a: &Self, b: &Self) -> std::cmp::Ordering {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.path.cmp(&b.path))
    }
}

impl MemoryIndex {
    pub fn active_body_paths(&self, body_hash: &str) -> StoreResult<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT relative_path FROM memory_entries WHERE body_hash=?1
             AND valid=1 AND status NOT IN ('forgotten','archived','superseded')",
        )?;
        Ok(statement.query_map([body_hash], |row| row.get(0))?.collect::<Result<_, _>>()?)
    }
    pub fn ranked_candidates(
        &self,
        request: &MemorySearch,
        terms: &QueryTerms,
        cap: usize,
    ) -> StoreResult<Vec<RankedCandidate>> {
        self.rank_current(request, terms, cap, None)
    }

    /// A single best-effort local expansion on a recall reader. No second busy wait, and
    /// abort common-term scans while SQLite is still ranking. Never expose a partial result.
    pub fn optional_recall_candidates(
        &self,
        request: &MemorySearch,
        terms: &QueryTerms,
        cap: usize,
        deadline: std::time::Instant,
    ) -> StoreResult<Option<Vec<RankedCandidate>>> {
        let expired = move || std::time::Instant::now() >= deadline;
        if expired() {
            return Ok(None);
        }
        self.connection.progress_handler(512, Some(expired))?;
        let result = super::cache::optional_read(|| self.ranked_candidates(request, terms, cap));
        self.connection.progress_handler(0, None::<fn() -> bool>)?;
        match result {
            Err(Error::Sqlite(error))
                if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
                    && expired() =>
            {
                Ok(None)
            }
            other => other.map(|rows| (!expired()).then_some(rows)),
        }
    }

    fn rank_current(
        &self,
        request: &MemorySearch,
        terms: &QueryTerms,
        cap: usize,
        mut capture: Option<&mut Vec<(i64, f64)>>,
    ) -> StoreResult<Vec<RankedCandidate>> {
        let cap = cap as u32;
        if terms.is_empty() {
            let mut statement = self.connection.prepare(RECENT)?;
            let mut rows =
                statement.query(params![request.include_inactive, request.category, cap])?;
            return Ok(parse_candidates(&mut rows, terms, false, None)?.hits);
        }
        let fts = terms.fts();
        let window = cap.saturating_mul(2);
        let first = {
            let mut statement = self.connection.prepare(RANK_WINDOW)?;
            let mut rows = statement.query(params![
                request.include_inactive,
                request.category,
                fts,
                cap,
                window
            ])?;
            parse_candidates(&mut rows, terms, true, capture.as_deref_mut())?
        };
        let mut candidates = if first.matched == window && first.eligible < cap {
            // A category or inactive notes can occupy the whole prefix. Reapply the
            // original filtered rank scan so an eligible match beyond it is never lost.
            if let Some(rows) = capture {
                rows.clear();
            }
            let mut statement = self.connection.prepare(RANKED)?;
            let mut rows =
                statement.query(params![request.include_inactive, request.category, fts, cap])?;
            parse_candidates(&mut rows, terms, false, None)?.hits
        } else {
            first.hits
        };
        candidates.sort_by(RankedCandidate::by_relevance);
        Ok(candidates)
    }

    pub fn recall_metadata(
        &self,
        candidate: &RankedCandidate,
    ) -> StoreResult<Option<MemoryMetadata>> {
        let metadata: Option<String> = self.connection.query_row(
            "SELECT metadata_json FROM memory_entries WHERE relative_path=?1 AND content_hash=?2 AND valid=1",
            params![candidate.path, candidate.hash],
            |row| row.get(0),
        ).optional()?;
        Ok(metadata.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn candidate_aliases(
        &self,
        path: &str,
        terms: &QueryTerms,
        mentioned_in: Option<&str>,
    ) -> StoreResult<Vec<String>> {
        let source = mentioned_in.map(crate::retrieval::lower);
        let mut statement = self.connection.prepare(
            "SELECT name_norm,name FROM memory_aliases WHERE relative_path=?1 ORDER BY name,name_norm",
        )?;
        let mut rows = statement.query([path])?;
        let mut names = Vec::new();
        while let Some(row) = rows.next()? {
            let seed: String = row.get(0)?;
            let alias: String = row.get(1)?;
            // Automatic recall needs evidence for the named entity before a second
            // search. A matching substring can still retrieve the original note.
            if source.as_ref().is_some_and(|query| !mentions_alias(query, &seed)) {
                continue;
            }
            if terms.expands_to(&seed, &alias) && !names.contains(&alias) {
                names.push(alias);
            }
            if names.len() == 2 {
                break;
            }
        }
        Ok(names)
    }
}

fn mentions_alias(query: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    query.match_indices(name).any(|(offset, _)| {
        let left = offset.checked_sub(1).and_then(|p| query.as_bytes().get(p));
        let right = query.as_bytes().get(offset + name.len());
        !(name.as_bytes()[0].is_ascii_alphanumeric() && left.is_some_and(u8::is_ascii_alphanumeric)
            || name.as_bytes()[name.len() - 1].is_ascii_alphanumeric()
                && right.is_some_and(u8::is_ascii_alphanumeric))
    })
}

#[derive(Default)]
struct CandidateRead {
    hits: Vec<RankedCandidate>,
    eligible: u32,
    matched: u32,
}

fn parse_candidates(
    rows: &mut Rows<'_>,
    terms: &QueryTerms,
    with_count: bool,
    mut capture: Option<&mut Vec<(i64, f64)>>,
) -> StoreResult<CandidateRead> {
    let mut result = CandidateRead::default();
    let now = UtcTimestamp::now();
    while let Some(row) = rows.next()? {
        if with_count {
            result.matched = row.get(13)?;
        }
        let Some(path) = row.get::<_, Option<String>>(0)? else {
            continue;
        };
        result.eligible += 1;
        if let Some(window) = capture.as_mut() {
            window.push((row.get(14)?, row.get(9)?));
        }
        let title: String = row.get(1)?;
        let updated_at = row
            .get::<_, String>(7)?
            .parse()
            .map_err(|_| Error::Invalid("memory index update timestamp"))?;
        let (lexical, excerpt) = if terms.is_empty() {
            (0, String::new())
        } else {
            let body = row.get_ref(8)?.as_str().map_err(|_| Error::Invalid("memory index body"))?;
            let Some(passage) = terms.passage(&format!("{title}\n{path}"), body, 400) else {
                continue;
            };
            (passage.score, passage.excerpt)
        };
        let relevance = 1.0 + f64::from(lexical) + (-row.get::<_, f64>(9)?).max(0.0);
        let score = r1_score(row, relevance, updated_at, now)?;
        result.hits.push(RankedCandidate {
            path,
            title,
            hash: row.get(2)?,
            body_hash: row.get(3)?,
            excerpt,
            score,
            updated_at,
        });
    }
    Ok(result)
}

fn r1_score(
    row: &Row<'_>,
    relevance: f64,
    updated_at: UtcTimestamp,
    now: UtcTimestamp,
) -> StoreResult<f64> {
    let importance = row.get::<_, f64>(4)?;
    let confidence = row.get::<_, f64>(5)?;
    let recall_weight = row.get::<_, f64>(6)?;
    let priority = ((importance - 1.0) / 4.0 + recall_weight.min(2.0) / 2.0 + confidence) / 3.0;
    let category = row.get_ref(10)?.as_str().map_err(|_| Error::Invalid("memory category"))?;
    let freshness = if matches!(
        category,
        "rules"
            | "conventions"
            | "decisions"
            | "architecture"
            | "commands"
            | "build"
            | "modules"
            | "user"
            | "environment"
    ) {
        1.0
    } else {
        let unknown =
            row.get_ref(12)?.as_str().map_err(|_| Error::Invalid("memory unknown fields"))?;
        // This column is a JSON array of serialized field names, separate from metadata_json.
        let fields: Vec<String> = serde_json::from_str(unknown)?;
        if fields.iter().any(|field| field == "updated_at") {
            0.75
        } else {
            let confirmed = row
                .get::<_, Option<String>>(11)?
                .map(|value| {
                    value.parse().map_err(|_| Error::Invalid("memory confirmation timestamp"))
                })
                .transpose()?;
            let age = (now.value() - confirmed.unwrap_or(updated_at).value()).whole_seconds().max(0)
                as f64
                / 86_400.0;
            2_f64.powf(-age / 90.0).max(0.5)
        }
    };
    Ok(relevance * (1.0 + 0.25 * priority) * freshness)
}
