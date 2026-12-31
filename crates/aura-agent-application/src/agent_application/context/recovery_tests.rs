//! What a request that still does not fit gives up last.
use super::*;
use aura_model_domain::ModelAttachmentSnapshot;

fn image(byte_length: u64) -> ModelAttachmentSnapshot {
    ModelAttachmentSnapshot {
        source_event_id: EventId::new(),
        artifact_id: ArtifactId::new(),
        file_reference_id: None,
        display_name: "page.png".into(),
        media_type: "image/png".into(),
        byte_length,
        content_hash: ContentHash::sha256(&byte_length.to_le_bytes()),
    }
}

fn over_the_window() -> ContextBudgetSnapshot {
    ContextBudgetSnapshot {
        policy: "test".into(),
        runtime_effective_window_tokens: 128_000,
        estimated_input_tokens: 200_000,
        effective_max_output_tokens: 8_192,
        output_reserve_tokens: 8_192,
        safety_reserve_tokens: 1_024,
        request_input_budget_tokens: 100_000,
        item_estimates: Vec::new(),
    }
}

#[test]
fn images_leave_the_request_largest_first_once_nothing_else_can() {
    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("preparation input");
    // A real preparation always has a history section; this one is empty.
    input.section_inputs.push(ContextSectionInput {
        kind: ContextSectionKind::RecentHistory,
        fragments: Vec::new(),
        compressibility: ContextCompressibility::CompressibleHistory,
        privacy_class: ContextPrivacyClass::ModelVisible,
    });
    let small = image(1_000);
    let large = image(900_000);
    input.attachments = vec![small.clone(), large.clone()];
    let budget = over_the_window();
    let mut deferred = BTreeSet::new();

    assert!(fit(&mut input, &budget, &mut deferred).expect("fit"), "an image is left to give up");
    assert_eq!(deferred, BTreeSet::from([large.artifact_id]), "the largest goes first");
    assert!(fit(&mut input, &budget, &mut deferred).expect("fit"));
    assert_eq!(deferred, BTreeSet::from([small.artifact_id, large.artifact_id]));
    assert!(!fit(&mut input, &budget, &mut deferred).expect("fit"), "nothing else is left");
}

#[test]
fn large_image_attachments_do_not_inflate_text_history_trimming_in_fit() {
    use aura_context_domain::{
        CONTEXT_BUDGET_POLICY_V1, ContextItemEstimate, PROVIDER_MEASURED_ESTIMATOR_ID,
        TokenEstimateExactness, TokenEstimatorIdentity,
    };
    use aura_context_runtime::IMAGE_UPPER_BOUND_ESTIMATOR_ID;

    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("preparation input");
    input.section_inputs.push(ContextSectionInput {
        kind: ContextSectionKind::RecentHistory,
        fragments: Vec::new(),
        compressibility: ContextCompressibility::CompressibleHistory,
        privacy_class: ContextPrivacyClass::ModelVisible,
    });
    // 10 plain assistant groups of ~30 KB each (~10K tokens each; 300 KB total text).
    let body = "a".repeat(30_000);
    input.recent_history_items = (0..10)
        .map(|_| LogicalConversationItem::Assistant {
            source_event_id: EventId::new(),
            content: Some(body.clone()),
            content_hash: Some(ContentHash::sha256(body.as_bytes())),
            tool_calls: Vec::new(),
            provider_history: None,
        })
        .collect();
    // 9 large 1.36 MB images (~12.3 MB total) counted at 1,600 tokens each.
    let mut estimates = vec![ContextItemEstimate {
        ordinal: 1,
        content_hash: ContentHash::sha256(b"text"),
        byte_length: 300_000,
        estimated_tokens: 100_000,
        estimator: TokenEstimatorIdentity {
            estimator_id: PROVIDER_MEASURED_ESTIMATOR_ID.to_owned(),
            estimator_version: 2,
            exactness: TokenEstimateExactness::Calibrated,
        },
    }];
    input.attachments = (0..9)
        .map(|idx| {
            let att = image(1_366_632 + idx);
            estimates.push(ContextItemEstimate {
                ordinal: 2 + idx as u32,
                content_hash: att.content_hash.clone(),
                byte_length: att.byte_length,
                estimated_tokens: 1_600,
                estimator: TokenEstimatorIdentity {
                    estimator_id: IMAGE_UPPER_BOUND_ESTIMATOR_ID.to_owned(),
                    estimator_version: 1,
                    exactness: TokenEstimateExactness::UpperBound,
                },
            });
            att
        })
        .collect();
    // Overflow by only 12,000 tokens (~36 KB of text): trimming 2 of 10 groups (~60 KB) is plenty.
    let budget = ContextBudgetSnapshot {
        policy: CONTEXT_BUDGET_POLICY_V1.to_owned(),
        runtime_effective_window_tokens: 128_000,
        estimated_input_tokens: 114_400,
        effective_max_output_tokens: 8_192,
        output_reserve_tokens: 8_192,
        safety_reserve_tokens: 6_400,
        request_input_budget_tokens: 102_400,
        item_estimates: estimates,
    };
    let mut deferred = BTreeSet::new();
    assert!(fit(&mut input, &budget, &mut deferred).expect("fit"));
    assert_eq!(
        input.recent_history_items.len(),
        8,
        "only 2 groups (~60 KB) are needed to free 12K tokens; image bytes must not cause all groups to be dropped"
    );
}
