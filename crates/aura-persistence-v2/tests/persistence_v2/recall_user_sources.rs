//! Exercise the actual round-header query, including its visibility boundary for recent rounds.
use aura_domain_common::{ContentHash, EventId, SessionId};
use aura_persistence_core::StoreResult;
use aura_persistence_v2::agent::rounds::recall_user_sources;
use rusqlite::{Connection, params};
use serde_json::json;

fn headers(messages: &[&str]) -> StoreResult<(Connection, SessionId)> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE events(owner TEXT,kind TEXT,version INTEGER,sequence INTEGER,event_id TEXT,created_at TEXT,payload TEXT);
    CREATE TABLE turn_tasks(session_id TEXT,state TEXT,payload TEXT);")?;
    let session = SessionId::new();
    for (i, text) in (0_i64..).zip(messages) {
        let id = EventId::new();
        let payload = json!({"text":text, "content_hash":ContentHash::blake3(text.as_bytes())});
        db.execute(
            "INSERT INTO events VALUES(?1,'agent.user_message',1,?2,?3,?4,?5)",
            params![
                format!("agent-user:{session}"),
                i + 1,
                id.to_string(),
                format!("2026-11-10T12:00:{i:02}Z"),
                payload.to_string()
            ],
        )?;
        db.execute(
            "INSERT INTO turn_tasks VALUES(?1,'completed',?2)",
            params![session.to_string(), json!({"root_user_event_id":id}).to_string()],
        )?;
    }
    Ok((db, session))
}

#[test]
fn file_names_do_not_displace_the_original_correction_from_a_long_request() -> StoreResult<()> {
    let previous = "月报的题名以前使用「项目名 · 月报」。记住题名规范的沿革以便后续交付。";
    let correction = "当前题名规范使用「月份 · 项目名」，以更正 B 为准。";
    let read = "用 fs.read 读取工作区根目录的 进度-3.md 全文，用两句话概括进度。不写文件。";
    let compact = "/compact\n\n保留题名规范的沿革、更正 B 及其出处，后续继续月报交付。";
    let latest = "继续月报交付，按当前题名规范写文件，并引用更正出处。项目名为「青杉」，月份为 2026 年 11 月。写成 Markdown 文件放在工作区根目录，不运行命令。";
    let file_hint = "Check the source checksum for 进度-3.md";
    let (db, session) =
        headers(&[previous, correction, file_hint, "Unrelated journal", read, compact, latest])?;
    let observed = |new_file: &str| -> StoreResult<Vec<String>> {
        let query = format!("{latest}\n{new_file}进度-3.md\n进度-2.md\n{compact}\n{read}");
        let hits = recall_user_sources(&db, session, &query, Some(latest), 3)?;
        assert!(hits.iter().any(|hit| hit.quote == file_hint));
        assert!(!hits.iter().any(|hit| hit.entry == "T4.1"));
        Ok(hits
            .into_iter()
            .filter(|h| h.entry == "T1.1" || h.entry == "T2.1")
            .map(|h| h.quote)
            .collect())
    };
    let before = observed("")?;
    let after = observed("2026 年 11 月 · 青杉.md\n")?;
    assert_eq!(before, after, "a new output file changed the existing user evidence");
    assert_eq!(after.first().map(String::as_str), Some(correction));
    assert!(after.iter().any(|q| q == previous));
    Ok(())
}

#[test]
fn file_evidence_remains_searchable_but_a_recent_opening_cannot_recall_itself() -> StoreResult<()> {
    let matches = "The release notes for seabird-lake.csv belong to the support team.";
    let unrequested = "Forest access code Quillwind";
    let latest = "继续";
    let (db, session) = headers(&[matches, "Unrelated journal entry", unrequested, latest])?;
    let query = format!("{latest}\nseabird-lake.csv\n{unrequested}");
    let hits = recall_user_sources(&db, session, &query, Some(latest), 2)?;
    assert_eq!(hits.iter().map(|h| h.entry.as_str()).collect::<Vec<_>>(), ["T1.1"]);
    assert_eq!(hits[0].quote, matches);
    Ok(())
}
