use aura_core_base::append_core_log;
use aura_domain_common::{CorrelationId, ErrorCategory, ErrorCode};
use aura_memory::MemoryError;
use aura_personal_instructions::PersonalInstructionsError;
use aura_runtime_contract::{IpcErrorEnvelope, IpcRequestTerminal};
use serde_json::json;
use std::collections::BTreeMap;

pub fn error(
    id: CorrelationId,
    code: &str,
    category: ErrorCategory,
    message: &str,
) -> IpcErrorEnvelope {
    IpcErrorEnvelope {
        code: ErrorCode::new(code).expect("static code"),
        category,
        message: message.into(),
        retryable: false,
        correlation_id: id,
        terminal: IpcRequestTerminal::Failed,
        details: BTreeMap::new(),
    }
}
pub fn classify(id: CorrelationId, cause: &anyhow::Error) -> IpcErrorEnvelope {
    if let Some(cause) = cause.downcast_ref::<PersonalInstructionsError>() {
        let (code, category, message) = match cause {
            PersonalInstructionsError::Conflict => (
                "personal_instructions.conflict",
                ErrorCategory::Conflict,
                "数据文件夹的 AGENTS.md 已变化。请重新载入，或保留当前编辑后用编辑器核对。",
            ),
            PersonalInstructionsError::TooLarge => (
                "personal_instructions.too_large",
                ErrorCategory::Validation,
                "个人指令超过大小上限。请缩短内容后再保存。",
            ),
            PersonalInstructionsError::Secret(_) => (
                "personal_instructions.secret",
                ErrorCategory::Validation,
                "个人指令疑似含有凭据。请移除后再保存。",
            ),
            PersonalInstructionsError::NoPrevious => (
                "personal_instructions.no_previous",
                ErrorCategory::Validation,
                "没有可恢复的上一次保存内容。请重新载入查看当前文件。",
            ),
            _ => (
                "personal_instructions.unavailable",
                ErrorCategory::Unavailable,
                "个人指令操作未完成。请重新载入并检查数据文件夹内 AGENTS.md 的权限。",
            ),
        };
        return error(id, code, category, message);
    }
    if let Some(memory) = cause.downcast_ref::<MemoryError>() {
        match memory {
            MemoryError::Conflict { current_hash }
            | MemoryError::File(aura_fs_tools::vault::VaultFileError::Conflict {
                current_hash: Some(current_hash),
            }) => {
                let mut conflict = error(
                    id,
                    "memory.conflict",
                    ErrorCategory::Conflict,
                    "笔记已经变化，本次修改未覆盖新版本。请刷新后重新核对。",
                );
                conflict.details.insert("current_hash".into(), json!(current_hash));
                return conflict;
            }
            MemoryError::ForgetState => {
                return error(
                    id,
                    "memory.wrong_state",
                    ErrorCategory::Validation,
                    "笔记的当前状态不适用这项操作。请刷新已遗忘列表或笔记详情。",
                );
            }
            MemoryError::ForgetRecordInvalid => {
                return error(
                    id,
                    "memory.forget_record_invalid",
                    ErrorCategory::Unavailable,
                    "无法核对这条笔记的遗忘记录。请检查数据目录的控制状态或从备份恢复后重试。",
                );
            }
            MemoryError::CanvasTagExpired { tag_id } => {
                let mut expired = error(
                    id,
                    "memory.canvas_tag_expired",
                    ErrorCategory::Validation,
                    "这个自动标签已过期。请清除标签筛选，或从当前标签中重新选择。",
                );
                expired.details.insert("tag_id".into(), json!(tag_id));
                return expired;
            }
            MemoryError::CanvasPositions => {
                return error(
                    id,
                    "memory.canvas_positions_unavailable",
                    ErrorCategory::Unavailable,
                    "无法读取画布固定位置，本次固定位置操作未保存。请检查数据文件夹中的 memory-canvas-pins.v1.json，修复权限或从备份恢复后重试。",
                );
            }
            MemoryError::CanvasViewChanged => {
                return error(
                    id,
                    "memory.canvas_stale",
                    ErrorCategory::Conflict,
                    "画布视图已更新，本次操作未保存。请在当前画布上重试。",
                );
            }
            MemoryError::CanvasNodeGone => {
                return error(
                    id,
                    "memory.canvas_node_gone",
                    ErrorCategory::Validation,
                    "这个圆已不在当前视图，本次操作未保存。请重新选择画布上的记忆或项目。",
                );
            }
            MemoryError::CanvasBusy => {
                let mut busy = error(
                    id,
                    "memory.canvas_busy",
                    ErrorCategory::Unavailable,
                    "记忆库正在更新索引，位置没有保存。请稍后重试。",
                );
                busy.retryable = true;
                return busy;
            }
            MemoryError::CanvasPinConflict { current_revision } => {
                let mut conflict = error(
                    id,
                    "memory.canvas_pin_conflict",
                    ErrorCategory::Conflict,
                    "这个圆的位置已更新，本次位置没有保存。请等画布更新后再拖动。",
                );
                conflict
                    .details
                    .insert("current_pin_revision".into(), json!(current_revision.to_string()));
                return conflict;
            }
            MemoryError::AssociationControl => {
                return error(
                    id,
                    "memory.control_unavailable",
                    ErrorCategory::Unavailable,
                    "关联控制文件无法核对。请检查 Aura 数据文件夹的文件、权限或备份，恢复后重试。",
                );
            }
            MemoryError::Capacity => {
                return error(
                    id,
                    "memory.vault_full",
                    ErrorCategory::Validation,
                    "这个 Vault 已达到 10,000 条用户笔记的上限，本次新增未保存。请将部分笔记移出此 Vault 后重试。",
                );
            }
            MemoryError::RebuildBusy => {
                let mut failure = error(
                    id,
                    "memory.rebuild_busy",
                    ErrorCategory::Unavailable,
                    "Vault 正在核对索引，本次重建尚未开始。请等索引就绪后重试。",
                );
                failure.retryable = true;
                return failure;
            }
            MemoryError::ImportLocation | MemoryError::ImportLimit | MemoryError::ImportState => {
                let (code, message) = match memory {
                    MemoryError::ImportLocation => (
                        "memory.import_location",
                        "无法读取所选来源。请选择 Vault 以外的本地 Markdown 或文本文件。",
                    ),
                    MemoryError::ImportLimit => {
                        ("memory.import_limit", "来源超过单次导入上限。请减少所选文件或分批导入。")
                    }
                    _ => (
                        "memory.import_state",
                        "导入任务或选择已变化。请重新打开导入，检查所选范围与任务状态。",
                    ),
                };
                return error(id, code, ErrorCategory::Validation, message);
            }
            _ => {}
        }
    }
    if matches!(
        cause.downcast_ref::<aura_workspace::WorkspaceError>(),
        Some(aura_workspace::WorkspaceError::Offline | aura_workspace::WorkspaceError::Archived)
    ) {
        return error(
            id,
            "memory.project_unavailable",
            ErrorCategory::Unavailable,
            "项目已归档或离线，无法打开它的记忆库。请先恢复项目或重新连接工作区后再试。",
        );
    }
    let conflict = cause.chain().any(|c| {
        matches!(
            c.downcast_ref::<aura_config::SettingsFacadeError>(),
            Some(aura_config::SettingsFacadeError::RevisionConflict { .. })
        ) || matches!(
            c.downcast_ref::<MemoryError>(),
            Some(
                MemoryError::Conflict { .. }
                    | MemoryError::File(aura_fs_tools::vault::VaultFileError::Conflict { .. })
            )
        )
    });
    // Log only the error class, never arbitrary external file content or secrets.
    let code = if conflict { "memory.conflict" } else { "memory.management_failed" };
    let kind =
        cause.chain().find_map(|error| error.downcast_ref::<MemoryError>().map(MemoryError::kind));
    append_core_log(code, json!({"correlation_id":id, "kind":kind.unwrap_or("Unknown")}));
    error(
        id,
        code,
        if conflict { ErrorCategory::Conflict } else { ErrorCategory::Validation },
        if conflict {
            "记忆或设置已变化，请刷新后重新预览。"
        } else {
            "记忆操作未完成。请校验 Vault、检查路径与文件权限后重试；修复需要重新预览。"
        },
    )
}
pub fn write_may_have_committed(cause: &anyhow::Error) -> bool {
    if let Some(error) = cause.downcast_ref::<PersonalInstructionsError>() {
        return error.write_may_have_committed();
    }
    if let Some(error) = cause.downcast_ref::<MemoryError>() {
        return error.write_may_have_committed();
    }
    if let Some(error) = cause.downcast_ref::<aura_config::SettingsFacadeError>() {
        return error.write_may_have_committed();
    }
    false
}

#[cfg(test)]
mod tests;
