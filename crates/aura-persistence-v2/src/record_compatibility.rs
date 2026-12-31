//! Which versions can read the records this build writes. Before this build first starts in place
//! of an older version, the launcher copies every store that version could not read afterwards,
//! so that going back puts the copy back instead of leaving it records it refuses.
use std::path::Path;

use aura_persistence_core::StoreResult;

/// The oldest version that reads every record this build writes. 0.2.0 and earlier refuse a
/// session file approval naming its Workspace's folder; 0.1.12 and earlier also refuse an
/// authorization scope naming a desktop program's consent, request options with a speed mode,
/// and queued messages with references or a desktop choice. 0.3.0 refuses a carried turn whose
/// stored assistant messages contain interim replies. 0.3.1 refuses sub-agent records with
/// delegated read scopes. 0.3.2 refuses a saved inspection with compaction cache receipts. 0.4.0
/// cannot read model request records kept once and compressed. Versions through 0.4.2
/// treat every resumed attempt as another submission of the shared user message.
pub const RECORDS_READABLE_SINCE: &str = "0.4.3";

/// Whether the execution store at `path` needs a copy before this build first starts in place of
/// `replacing` (unknown: any older version): this build migrates it, or `replacing` would refuse
/// what this build writes into it.
pub fn copy_before_start(path: &Path, replacing: Option<&str>) -> StoreResult<bool> {
    Ok(crate::migration_pending(path)? || (path.is_file() && refuses_records(replacing)))
}

fn refuses_records(replacing: Option<&str>) -> bool {
    let parts = |version: &str| -> Vec<u64> {
        version.split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    replacing.is_none_or(|version| parts(version) < parts(RECORDS_READABLE_SINCE))
}

#[cfg(test)]
mod tests {
    use super::refuses_records;

    #[test]
    fn versions_compare_by_number_and_an_unknown_one_refuses() {
        assert!(refuses_records(Some("0.1.7")));
        assert!(refuses_records(Some("0.0.9")));
        assert!(refuses_records(None));
        assert!(refuses_records(Some("0.1.12")), "0.1.12 refuses what 0.2.0 stores");
        assert!(refuses_records(Some("0.2.0")), "0.2.0 refuses what 0.3.0 stores");
        assert!(refuses_records(Some("0.3.0")), "0.3.0 cannot read carried interim replies");
        assert!(refuses_records(Some("0.3.1")), "0.3.1 cannot read delegated read scopes");
        assert!(refuses_records(Some("0.3.2")), "0.3.2 cannot read summary cache receipts");
        assert!(refuses_records(Some("0.4.0")), "0.4.0 cannot read compressed request records");
        assert!(refuses_records(Some("0.4.1")));
        assert!(refuses_records(Some("0.4.2")), "an attempt is not another user submission");
        assert!(!refuses_records(Some("0.4.3")));
        assert!(!refuses_records(Some("0.10.0")));
        assert!(!refuses_records(Some("1.0.0")));
    }
}
