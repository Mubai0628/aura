use super::*;

pub(super) fn append(
    items: &mut [LogicalConversationItem],
    notices: &BTreeMap<EventId, Vec<String>>,
) -> Vec<ModelEgressSourceDraft> {
    let mut egress = Vec::with_capacity(notices.len());
    for item in items {
        let event = item.source_event_id();
        let Some(lines) = notices.get(&event) else { continue };
        let (content, content_hash, data_class) = match item {
            LogicalConversationItem::User { content, content_hash, .. } => {
                (content, content_hash, NetworkDataClass::UserFileContent)
            }
            LogicalConversationItem::ToolResult { content, content_hash, .. } => {
                (content, content_hash, NetworkDataClass::WorkspaceSource)
            }
            LogicalConversationItem::Assistant { .. } => continue,
        };
        for line in lines {
            if !content.split('\n').any(|existing| existing == line) {
                content.push('\n');
                content.push_str(line);
            }
        }
        *content_hash = ContentHash::sha256(content.as_bytes());
        let text = lines.join("\n");
        // Core's annotation is counted and authorized separately from the original user text.
        egress.push(ModelEgressSourceDraft {
            source_ref: ContextSourceRef::RuntimeState {
                state_kind: format!("agent.image_notice.{event}"),
                state_revision: Revision::INITIAL,
            },
            source_kind: ModelEgressSourceKind::AuraCore,
            data_class,
            authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
            content_hash: ContentHash::sha256(text.as_bytes()),
            byte_length: text.len() as u64,
        });
    }
    egress
}
