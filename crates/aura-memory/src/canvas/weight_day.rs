use super::persistence;
use crate::{MemoryError, MemoryResult, MemoryWeightDayRecovery};
use aura_domain_common::{ArtifactId, UtcTimestamp, display_path};
use aura_windows_platform::{
    final_path_within, handle_bound_move_existing, hold_directory_chain, open_held_for_recovery,
};
use std::{
    io::BufReader,
    path::{Path, PathBuf},
};

type Day = (i64, Option<MemoryWeightDayRecovery>);

/// The stored day only advances on a content or usage event. Recovery starts a new day.
pub(super) fn load(path: &Path, today: i64, advance: bool) -> Day {
    match persistence::read_versioned::<i64>(path) {
        Ok(Some((day, _))) if !advance || day >= today => (day, None),
        Ok(Some((_, hash))) => store(path, today, Some(hash), None),
        Ok(None) => store(path, today, None, None),
        Err(_) => match preserve_unreadable(path) {
            Ok(Existing::Valid(day)) => (day, None),
            Ok(Existing::Moved(backup, reason)) => store(
                path,
                today,
                None,
                Some(MemoryWeightDayRecovery {
                    message: format!(
                        "原权重评价日文件{reason}，已原样改名保留。权重从今天起计算。可检查保留文件或恢复备份。"
                    ),
                    backup_path: Some(display_path(&backup)),
                }),
            ),
            Err(_) => (
                today,
                Some(MemoryWeightDayRecovery {
                    message: format!(
                        "权重评价日文件无法读取或安全改名，原件保留在 {}。本次从今天起计算权重。请检查文件和目录权限或恢复备份后重新启动。",
                        display_path(path)
                    ),
                    backup_path: None,
                }),
            ),
        },
    }
}

fn store(
    path: &Path,
    today: i64,
    expected: Option<String>,
    recovery: Option<MemoryWeightDayRecovery>,
) -> Day {
    if let Err(error) = persistence::save_if_current(path, expected, &today) {
        // A concurrent startup can finish the same recovery first. Its valid day wins.
        if matches!(
            error,
            MemoryError::Conflict { .. }
                | MemoryError::File(aura_fs_tools::vault::VaultFileError::Conflict { .. })
        ) && let Ok(Some(current)) = persistence::read::<i64>(path)
        {
            return (current, recovery);
        }
        return (
            today,
            Some(MemoryWeightDayRecovery {
                message: format!(
                    "无法在 {} 保存权重评价日。本次从今天起计算权重。请检查数据目录权限后重新启动。",
                    display_path(path)
                ),
                backup_path: recovery.and_then(|notice| notice.backup_path),
            }),
        );
    }
    (today, recovery)
}

enum Existing {
    Valid(i64),
    Moved(PathBuf, &'static str),
}

fn preserve_unreadable(path: &Path) -> MemoryResult<Existing> {
    let parent_path = path.parent().ok_or(MemoryError::AssociationControl)?;
    let chain = hold_directory_chain(parent_path, false)
        .map_err(|_| MemoryError::AssociationControl)?
        .ok_or(MemoryError::AssociationControl)?;
    let parent = chain.last().ok_or(MemoryError::AssociationControl)?;
    let leaf = path.file_name().and_then(|s| s.to_str()).ok_or(MemoryError::AssociationControl)?;
    let source = open_held_for_recovery(&parent.info().final_path.join(leaf))?;
    let info = source.info();
    if info.is_directory
        || info.is_reparse_point
        || info.number_of_links != 1
        || !final_path_within(parent.info(), info)
    {
        return Err(MemoryError::AssociationControl);
    }
    // Recheck through the same handle used for the move in case the user already repaired it.
    let reason = if source.file().metadata()?.len() > persistence::MAX_DERIVED_BYTES {
        "超过控制文件的大小上限"
    } else {
        match serde_json::from_reader::<_, i64>(BufReader::new(source.file())) {
            Ok(day) => return Ok(Existing::Valid(day)),
            Err(e) if e.is_io() => "无法读取内容",
            Err(_) => "不是有效的 JSON 整数",
        }
    };
    let utc = UtcTimestamp::now().value().unix_timestamp_nanos();
    let name = format!("{leaf}.corrupt-{utc}-{}", ArtifactId::new());
    handle_bound_move_existing(&source, parent, name.as_ref())
        .map_err(|_| MemoryError::AssociationControl)?;
    Ok(Existing::Moved(parent_path.join(name), reason))
}
