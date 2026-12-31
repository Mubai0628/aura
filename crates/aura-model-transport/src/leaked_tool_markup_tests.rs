use aura_domain_common::{ModelContentBlockId, ModelStepId};
use aura_model_domain::{
    AssistantContentBlock, ModelStreamEvent, ModelUsage, NormalizedModelOutput,
    NormalizedStopReason, UsageSource,
};

use super::LeakedToolMarkupGuard;

fn feed_chunks(tools_exposed: bool, chunks: &[&str]) -> (String, bool) {
    let block_id = ModelContentBlockId::new();
    let mut guard = LeakedToolMarkupGuard::new(tools_exposed);
    let mut emitted = String::new();
    for chunk in chunks {
        let (events, detected) = guard.filter(vec![ModelStreamEvent::AssistantTextDelta {
            block_id,
            text: (*chunk).to_owned(),
        }]);
        if detected {
            return (emitted, true);
        }
        for event in events {
            if let ModelStreamEvent::AssistantTextDelta { text, .. } = event {
                emitted.push_str(&text);
            }
        }
    }
    let (events, detected) = guard.filter(vec![ModelStreamEvent::ResponseCompleted {
        stop_reason: NormalizedStopReason::EndTurn,
    }]);
    for event in events {
        if let ModelStreamEvent::AssistantTextDelta { text, .. } = event {
            emitted.push_str(&text);
        }
    }
    (emitted, detected)
}

#[test]
fn detects_leaked_dsml_invoke_split_across_chunks_without_emitting_markup() {
    let (emitted, detected) = feed_chunks(
        true,
        &[
            "Phase 2 完成，进入 Phase 3。\n<",
            "\u{FF5C}DS",
            "ML\u{FF5C} inv",
            "oke name=\"todo_update</\u{FF5C}DSML\u{FF5C} parameter>",
        ],
    );
    assert!(detected, "leaked DSML invoke must be detected");
    assert_eq!(emitted, "Phase 2 完成，进入 Phase 3。\n");
    assert!(!emitted.contains("DSML"), "raw DSML must never reach visible deltas");
}

#[test]
fn detects_ascii_bar_double_bar_and_legacy_tool_markers() {
    for marker in [
        "准备执行\n<|DSML|invoke name=\"fs_read\">",
        "准备执行\n<\u{FF5C}\u{FF5C}DSML\u{FF5C}\u{FF5C} invoke name=\"fs_read\">",
        "准备执行\n<\u{FF5C}DSML\u{FF5C}function_calls>",
        "准备执行\n</\u{FF5C}DSML\u{FF5C} calls>",
        "准备执行\n<\u{FF5C}tool\u{2581}calls\u{2581}begin\u{FF5C}>",
    ] {
        let (emitted, detected) = feed_chunks(true, &[marker]);
        assert!(detected, "expected detection for {marker}");
        assert!(
            !emitted.contains("DSML") && !emitted.contains("tool\u{2581}call"),
            "leaked marker must never emit: {emitted:?}"
        );
    }
}

#[test]
fn ignores_dsml_inside_fenced_and_inline_markdown_code() {
    let fenced = "说明：\n```xml\n<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">\n</\u{FF5C}DSML\u{FF5C} calls>\n```\n正常结束。";
    let (emitted, detected) = feed_chunks(true, &[fenced]);
    assert!(!detected, "fenced code block must not trigger");
    assert_eq!(emitted, fenced);

    let inline = "遇到 `<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">` 属于协议标签。";
    let (emitted, detected) = feed_chunks(true, &[inline]);
    assert!(!detected, "inline code span must not trigger");
    assert_eq!(emitted, inline);
}

#[test]
fn detects_leaked_dsml_after_closed_code_block_or_blank_line() {
    let after_fence = "```xml\n<tag />\n```\n<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">";
    let (_, detected) = feed_chunks(true, &[after_fence]);
    assert!(detected, "DSML after a closed fenced block must be detected");

    let after_unclosed_tick = "引用 `未闭合\n\n<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">";
    let (_, detected) = feed_chunks(true, &[after_unclosed_tick]);
    assert!(detected, "blank line resets unclosed inline tick");
}

#[test]
fn disabled_when_no_tools_are_exposed_and_flushes_normal_angle_brackets() {
    let raw = "<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">";
    let (emitted, detected) = feed_chunks(false, &[raw]);
    assert!(!detected);
    assert_eq!(emitted, raw);

    let prose = "a < b && <div>ok</div> && <<end <";
    let (emitted, detected) = feed_chunks(true, &["a < b && <di", "v>ok</div> && <<end <"]);
    assert!(!detected);
    assert_eq!(emitted, prose);

    let nested = "prefix <<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">";
    let (emitted, detected) = feed_chunks(true, &[nested]);
    assert!(detected, "nested `<` before DSML must still be caught");
    assert!(!emitted.contains("DSML"));
}

#[test]
fn final_output_check_catches_leaked_dsml_even_with_other_blocks() {
    let output = NormalizedModelOutput {
        model_step_id: ModelStepId::new(),
        provider_request_id: None,
        assistant_blocks: vec![AssistantContentBlock {
            block_id: ModelContentBlockId::new(),
            text: "执行中。\n<\u{FF5C}DSML\u{FF5C} invoke name=\"fs_read\">".to_owned(),
            provider_reference: None,
        }],
        reasoning_blocks: Vec::new(),
        tool_calls: Vec::new(),
        refusal: None,
        stop_reason: NormalizedStopReason::EndTurn,
        usage: ModelUsage {
            input_tokens: 10,
            output_tokens: 20,
            total_tokens: 30,
            reasoning_tokens: None,
            cached_input_tokens: None,
            cache_write_tokens: None,
            source: UsageSource::ProviderReported,
        },
        provider_continuation: None,
        raw_response_ref: None,
    };
    assert!(LeakedToolMarkupGuard::check_output(&output, true));
    assert!(!LeakedToolMarkupGuard::check_output(&output, false));
}
