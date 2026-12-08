use super::*;

#[test]
fn image_usage_follows_its_message_or_tool_result() {
    let mut input = tool_continuation_input(false);
    let estimators = ContextEstimatorRegistry::default().counting_unmeasured_by_bytes();
    let compiler = ContextPreparationCompiler::new(&estimators);
    let ContextPreparationCompilationOutcome::Prepared(before) =
        compiler.compile(input.clone()).expect("compile without images")
    else {
        panic!("base context should fit");
    };
    for item in &input.recent_history_items {
        let (kind, source_kind, data_class, authorization_basis) = match item {
            LogicalConversationItem::User { .. } => (
                "user",
                ModelEgressSourceKind::UserEvent,
                NetworkDataClass::UserFileContent,
                ModelEgressAuthorizationBasis::UserSubmission,
            ),
            LogicalConversationItem::ToolResult { .. } => (
                "tool",
                ModelEgressSourceKind::ToolResult,
                NetworkDataClass::WorkspaceSource,
                ModelEgressAuthorizationBasis::ModelChannelPolicy,
            ),
            _ => continue,
        };
        let artifact_id = ArtifactId::new();
        let content_hash = ContentHash::sha256(kind.as_bytes());
        let byte_length = 6_144;
        input.attachments.push(ModelAttachmentSnapshot {
            source_event_id: item.source_event_id(),
            artifact_id,
            file_reference_id: None,
            display_name: format!("{kind}.png"),
            media_type: "image/png".to_owned(),
            byte_length,
            content_hash: content_hash.clone(),
        });
        input.attachment_egress_sources.push(ModelEgressSourceDraft {
            source_ref: ContextSourceRef::Artifact { artifact_id },
            source_kind,
            data_class,
            authorization_basis,
            content_hash,
            byte_length,
        });
    }
    assert_eq!(input.attachments.len(), 2);
    let ContextPreparationCompilationOutcome::Prepared(after) =
        compiler.compile(input).expect("compile with images")
    else {
        panic!("context with images should fit");
    };
    let tokens = |draft: &PreparedContextDraft, kind: ContextUsageKind| {
        draft
            .context
            .snapshot
            .context_usage
            .segments
            .iter()
            .find(|segment| segment.kind == kind)
            .map_or(0, |segment| segment.estimated_tokens)
    };
    for (name, kind) in [
        ("tool.png", ContextUsageKind::ToolsAndResults),
        ("user.png", ContextUsageKind::Conversation),
    ] {
        let image_tokens = after
            .prompt_inspector
            .attachments
            .iter()
            .find(|attachment| attachment.display_name == name)
            .and_then(|attachment| attachment.estimated_tokens)
            .expect("image budget");
        assert!(image_tokens > 0);
        assert_eq!(tokens(&after, kind) - tokens(&before, kind), image_tokens);
    }
    assert_eq!(
        tokens(&after, ContextUsageKind::BackgroundAndCompaction),
        tokens(&before, ContextUsageKind::BackgroundAndCompaction),
    );
}

#[test]
fn image_attachment_usage_keeps_the_user_source_separate_from_the_projection_note() {
    let input = tool_continuation_input(false);
    let (event, authored, original_hash) = input
        .recent_history_items
        .iter()
        .find_map(|item| match item {
            LogicalConversationItem::User { source_event_id, content, content_hash } => {
                Some((*source_event_id, content.clone(), content_hash.clone()))
            }
            _ => None,
        })
        .expect("authenticated history");
    let line = "[Image omitted from this request. Ask the user to attach it again.]";
    let notices = BTreeMap::from([(event, vec![line.to_owned()])]);
    let registry = ContextEstimatorRegistry::default();
    let ContextPreparationCompilationOutcome::Prepared(draft) =
        ContextPreparationCompiler::new(&registry)
            .with_image_notices(&notices)
            .compile(input)
            .expect("project the note")
    else {
        panic!("fixture context should fit");
    };
    let Some(LogicalConversationItem::User { content, content_hash, .. }) =
        draft.context.conversation_items.iter().find(|item| item.source_event_id() == event)
    else {
        panic!("the original user item remains");
    };
    assert_eq!(*content, format!("{authored}\n{line}"));
    assert_eq!(*content_hash, ContentHash::sha256(content.as_bytes()));
    let sources = &draft.context.model_egress_manifest.items;
    assert!(sources.iter().any(|source| {
        source.source_ref == ContextSourceRef::Event { event_id: event }
            && source.content_hash == original_hash
            && source.authorization_basis == ModelEgressAuthorizationBasis::UserSubmission
    }));
    assert!(sources.iter().any(|source| {
        source.content_hash == ContentHash::sha256(line.as_bytes())
            && source.source_kind == ModelEgressSourceKind::AuraCore
    }));
}
