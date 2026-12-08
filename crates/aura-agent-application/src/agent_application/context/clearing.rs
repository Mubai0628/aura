//! Preserve previously projected tool results and shorten completed tool inputs.
use super::*;
use std::collections::BTreeMap;

/// Preserve admitted references, upgrading old paging instructions during the next projection.
pub(super) async fn keep_cleared(
    app: &Arc<AgentApplication>,
    input: &mut ContextPreparationInput,
) -> anyhow::Result<()> {
    let kept: BTreeMap<_, _> = input
        .previous_snapshot
        .iter()
        .flat_map(|snapshot| &snapshot.conversation_items)
        .filter_map(|item| match item {
            LogicalConversationItem::ToolResult { source_event_id, content, .. }
                if is_tool_result_reference(content) =>
            {
                Some((*source_event_id, item))
            }
            _ => None,
        })
        .collect();
    let needs_size = input.recent_history_items.iter().filter_map(|item| {
        let LogicalConversationItem::ToolResult { tool_call_id, source_event_id, content, .. } = item else {
            return None;
        };
        if is_tool_result_reference(content)
            && matches!(kept.get(source_event_id), Some(LogicalConversationItem::ToolResult { content, .. })
                if is_legacy_cleared_tool_result(content))
        {
            Some(*tool_call_id)
        } else {
            None
        }
    }).collect::<std::collections::BTreeSet<_>>();
    let original_sizes = if needs_size.is_empty() {
        BTreeMap::new()
    } else {
        let session = input.request.session_id;
        app.store
            .read(
                StoreStep::run(input.request.agent_run_id, "agent.context.reference_sizes"),
                move |db| {
                    Ok(needs_size
                        .into_iter()
                        .filter_map(|call| {
                            context::read::tool_result_byte_length(db, session, call)
                                .ok()
                                .map(|bytes| (call, bytes))
                        })
                        .collect::<BTreeMap<_, _>>())
                },
            )
            .await?
    };

    let mut changed = false;
    for item in &mut input.recent_history_items {
        let LogicalConversationItem::ToolResult { source_event_id, content, .. } = item else {
            continue;
        };
        let Some(prior) = kept.get(source_event_id) else { continue };
        let mut updated = (*prior).clone();
        if let LogicalConversationItem::ToolResult {
            tool_name,
            tool_call_id,
            content: previous,
            content_hash,
            ..
        } = &mut updated
        {
            let bytes = original_sizes
                .get(tool_call_id)
                .copied()
                .or_else(|| (!is_tool_result_reference(content)).then_some(content.len() as u64));
            if let Some(notice) =
                refresh_tool_result_reference(previous, tool_name, *tool_call_id, bytes)
            {
                *content_hash = ContentHash::sha256(notice.as_bytes());
                *previous = notice;
            }
        }
        if *item != updated {
            *item = updated;
            changed = true;
        }
    }
    if changed {
        rebuild(input)?;
    }
    Ok(())
}

/// A call's long text is not repeated once it has run
/// ([`aura_context_runtime::shorten_long_arguments`]).
pub(super) fn shorten_arguments(input: &mut ContextPreparationInput) -> anyhow::Result<()> {
    if aura_context_runtime::shorten_long_arguments(&mut input.recent_history_items) == 0 {
        return Ok(());
    }
    rebuild(input)
}

/// The history section, rebuilt from the items as the request will show them.
pub(in crate::agent_application) fn rebuild(
    input: &mut ContextPreparationInput,
) -> anyhow::Result<()> {
    let history = input
        .section_inputs
        .iter_mut()
        .find(|section| section.kind == ContextSectionKind::RecentHistory)
        .ok_or_else(|| anyhow::anyhow!("context.history_section_missing"))?;
    let peer = history.fragments.iter().find(|f| f.source_kind == ModelEgressSourceKind::PeerTask);
    history.fragments = input
        .recent_history_items
        .iter()
        .map(|item| {
            let mut fragment = history_fragment(item)?;
            // A peer envelope uses a User conversation slot, with its original source authority.
            if let Some(peer) = peer.filter(|peer| peer.source_ref == fragment.source_ref) {
                fragment.source_kind = peer.source_kind;
                fragment.authorization_basis = peer.authorization_basis.clone();
                fragment.data_class = peer.data_class;
            }
            Ok(fragment)
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(())
}
