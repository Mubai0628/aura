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
