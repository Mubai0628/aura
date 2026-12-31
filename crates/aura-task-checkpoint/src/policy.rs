use super::*;
use crate::codec;
use aura_agent_domain::CheckpointPolicy;
use rusqlite::Connection;
pub(super) const MIB: u64 = 1024 * 1024;

pub(super) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub(super) fn validate(p: &CheckpointPolicy) -> Result<()> {
    ensure!(
        (1..=3650).contains(&p.retention_days)
            && (1..=10000).contains(&p.recent_tasks)
            && (16..=1048576).contains(&p.soft_limit_mib)
            && (64..=1048576).contains(&p.hard_limit_mib)
            && p.soft_limit_mib < p.hard_limit_mib,
        "checkpoint.invalid_policy"
    );
    Ok(())
}
pub(super) fn get(db: &Connection) -> Result<CheckpointPolicy> {
    let raw: Option<Vec<u8>> =
        db.query_row("SELECT policy FROM controls WHERE id=1", [], |r| r.get(0))?;
    let p = raw
        .map(|data| codec::unpack(&data, "aura-checkpoint-v2/policy"))
        .transpose()?
        .unwrap_or_default();
    validate(&p)?;
    Ok(p)
}
pub(super) fn set(db: &Connection, settings: &CheckpointPolicy) -> Result<()> {
    validate(settings)?;
    let bytes = codec::pack(settings, "aura-checkpoint-v2/policy")?;
    ensure!(
        db.execute("UPDATE controls SET policy=? WHERE id=1", [bytes])? == 1,
        "checkpoint.missing_control"
    );
    Ok(())
}
