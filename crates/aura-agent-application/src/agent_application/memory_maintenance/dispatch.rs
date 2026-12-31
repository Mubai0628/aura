//! Tool call dispatcher for private memory-maintenance draft operations.
use super::*;
use aura_memory::MemoryWorkspace;

impl AgentApplication {
    pub(super) async fn dispatch_draft_tool(
        &self,
        workspace: &MemoryWorkspace,
        refs: &mut staging::RefRegistry,
        staging: &mut staging::DraftStaging,
        call: &NormalizedToolCall,
    ) -> (String, bool, bool, bool) {
        match call.tool_name.as_str() {
            tools::TOOL_SEARCH => {
                let args = match tools::SearchMemoriesArgs::parse(&call.arguments_json) {
                    Ok(args) => args,
                    Err(error) => {
                        return (
                            format!("Invalid search_memories arguments: {error}"),
                            true,
                            true,
                            false,
                        );
                    }
                };
                match self.search_maintenance_memories(workspace, &args.query, args.scope).await {
                    Ok(hits) => {
                        let items: Vec<serde_json::Value> = hits
                            .into_iter()
                            .take(10)
                            .map(|(scope, snap)| {
                                let truncated =
                                    snap.body.chars().count() > staging::EXPANDED_FULL_BODY_CHARS;
                                let body = if truncated {
                                    staging::truncate_chars(
                                        &snap.body,
                                        staging::EXPANDED_PREVIEW_CHARS,
                                    )
                                } else {
                                    snap.body.clone()
                                };
                                let title = snap.title.clone();
                                let category = snap.category.clone();
                                let tags = snap.tags.clone();
                                let ref_id = refs.register_snapshot(scope, snap);
                                serde_json::json!({
                                    "ref_id": ref_id,
                                    "scope": scope,
                                    "category": category,
                                    "title": title,
                                    "tags": tags,
                                    "truncated": truncated,
                                    "body": body,
                                })
                            })
                            .collect();
                        (serde_json::json!({ "matches": items }).to_string(), false, true, false)
                    }
                    Err(error) => (format!("search_memories failed: {error}"), true, true, false),
                }
            }
            tools::TOOL_READ => {
                let args = match tools::ReadMemoryArgs::parse(&call.arguments_json) {
                    Ok(args) => args,
                    Err(error) => {
                        return (
                            format!("Invalid read_memory arguments: {error}"),
                            true,
                            true,
                            false,
                        );
                    }
                };
                let Some(known) = refs.get(&args.ref_id).cloned() else {
                    return (
                        format!(
                            "Unknown ref_id \"{}\". Use a ref_id from existing_memories, memory_catalog, or search_memories.",
                            args.ref_id
                        ),
                        true,
                        true,
                        false,
                    );
                };
                let snapshot = match known.full {
                    Some(snap) => Ok(snap),
                    None => {
                        let id = known.id;
                        self.with_scoped_vault(workspace, known.scope, move |vault| {
                            vault.maintenance_read_snapshot(id)
                        })
                        .await
                    }
                };
                match snapshot {
                    Ok(snap) => {
                        let out = serde_json::json!({
                            "ref_id": known.ref_id,
                            "scope": known.scope,
                            "path": snap.path,
                            "category": snap.category,
                            "tags": snap.tags,
                            "importance": snap.importance,
                            "title": snap.title,
                            "body": snap.body,
                        });
                        refs.set_snapshot(known.scope, snap);
                        (out.to_string(), false, true, false)
                    }
                    Err(error) => (format!("read_memory failed: {error}"), true, true, false),
                }
            }
            tools::TOOL_EDIT => {
                let args = match tools::EditMemoryArgs::parse(&call.arguments_json) {
                    Ok(args) => args,
                    Err(error) => {
                        return (
                            format!("Invalid edit_memory arguments: {error}"),
                            true,
                            false,
                            true,
                        );
                    }
                };
                let Some(known) = refs.get(&args.ref_id).cloned() else {
                    return (
                        format!(
                            "Unknown ref_id \"{}\". Use a ref_id from existing_memories, memory_catalog, or search_memories.",
                            args.ref_id
                        ),
                        true,
                        false,
                        true,
                    );
                };
                let snapshot = match known.full.clone() {
                    Some(snap) => Ok(snap),
                    None => {
                        let id = known.id;
                        self.with_scoped_vault(workspace, known.scope, move |vault| {
                            vault.maintenance_read_snapshot(id)
                        })
                        .await
                    }
                };
                let snap = match snapshot {
                    Ok(snap) => {
                        refs.set_snapshot(known.scope, snap.clone());
                        snap
                    }
                    Err(error) => {
                        return (
                            format!("Failed to load note for ref_id \"{}\": {error}", known.ref_id),
                            true,
                            false,
                            true,
                        );
                    }
                };
                match staging.apply_edit(&known, &snap, args) {
                    Ok(draft_id) => (
                        serde_json::json!({
                            "ok": true,
                            "draft_id": draft_id,
                            "ref_id": known.ref_id
                        })
                        .to_string(),
                        false,
                        false,
                        false,
                    ),
                    Err(error) => (error, true, false, true),
                }
            }
            tools::TOOL_CREATE => {
                let args = match tools::CreateMemoryArgs::parse(&call.arguments_json) {
                    Ok(args) => args,
                    Err(error) => {
                        return (
                            format!("Invalid create_memory arguments: {error}"),
                            true,
                            false,
                            true,
                        );
                    }
                };
                match staging.apply_create(args) {
                    Ok(draft_id) => (
                        serde_json::json!({ "ok": true, "draft_id": draft_id }).to_string(),
                        false,
                        false,
                        false,
                    ),
                    Err(error) => (error, true, false, true),
                }
            }
            tools::TOOL_EVENT => {
                let args = match tools::RecordEventArgs::parse(&call.arguments_json) {
                    Ok(args) => args,
                    Err(error) => {
                        return (
                            format!("Invalid record_event arguments: {error}"),
                            true,
                            false,
                            true,
                        );
                    }
                };
                match staging.apply_event(args) {
                    Ok(draft_id) => (
                        serde_json::json!({ "ok": true, "draft_id": draft_id }).to_string(),
                        false,
                        false,
                        false,
                    ),
                    Err(error) => (error, true, false, true),
                }
            }
            other => (
                format!(
                    "Unknown tool \"{other}\". Use only search_memories, read_memory, edit_memory, create_memory, or record_event."
                ),
                true,
                false,
                true,
            ),
        }
    }
}
