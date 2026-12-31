//! Common validation of live and recovered background receipts.
use aura_domain_common::ModelStepId;
use aura_model_domain::{NormalizedModelOutput, NormalizedStopReason};
use std::{borrow::Cow, fmt::Write as _};

/// The printable form used by both the context envelope and the model request.
/// The source itself stays untouched for display, verification and egress authorization.
pub fn printable_context_text(value: &str) -> Cow<'_, str> {
    let value = value.trim_start_matches('\u{feff}');
    let needs_escape = |character: char| {
        (character.is_control() || character == '\u{feff}') && !matches!(character, '\n' | '\t')
    };
    if !value.chars().any(needs_escape) {
        return Cow::Borrowed(value);
    }
    let mut text = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\r' {
            chars.next_if_eq(&'\n');
            text.push('\n');
        } else if needs_escape(character) {
            write!(&mut text, "\\u{:04x}", u32::from(character)).expect("writing to String");
        } else {
            text.push(character);
        }
    }
    Cow::Owned(text)
}

const OPEN: &str = "<summary>";
const CLOSE: &str = "</summary>";
/// Words a first line uses that only announces the summary ("Here is the summary:").
const ANNOUNCING: [&str; 3] = ["summary", "摘要", "总结"];
const MINIMUM_STRAY_TOOL_SUMMARY_CHARS: usize = 120;
const MINIMUM_STRAY_TOOL_SUMMARY_LINES: usize = 3;
const ALTERNATE_STRAY_TOOL_SUMMARY_CHARS: usize = 240;

/// Whether the answer holds a summary between both its tags.
pub fn has_complete_summary(output: &str) -> bool {
    output.rfind(CLOSE).is_some_and(|end| output[..end].contains(OPEN))
}

fn is_announcing_line(first: &str, rest: &str) -> bool {
    !rest.trim().is_empty()
        && first.trim_end().ends_with([':', '：'])
        && ANNOUNCING.iter().any(|word| first.to_lowercase().contains(word))
}

fn strip_announcing_line(input: &str) -> &str {
    let answer = input.trim_start();
    match answer.split_once('\n') {
        Some((first, rest)) if is_announcing_line(first, rest) => rest,
        _ => answer,
    }
}

fn strip_trailing_close_tag(input: &str) -> &str {
    let trimmed = input.trim();
    trimmed.strip_suffix(CLOSE).map_or(trimmed, str::trim_end)
}

fn fence_prefix_len(line: &str) -> usize {
    line.bytes().take_while(|byte| *byte == b'`').count()
}

fn is_wrappable_fence_info(info: &str) -> bool {
    matches!(
        info.trim().to_ascii_lowercase().as_str(),
        "" | "markdown" | "md" | "text" | "txt" | "summary"
    )
}

/// Strips a single outer markdown/text code fence when the entire text sits inside it,
/// without corrupting documents that contain multiple separate fenced blocks or code languages.
fn strip_outer_fence(input: &str) -> &str {
    let trimmed = input.trim();
    let Some((first_line, after_first)) = trimmed.split_once('\n') else {
        return trimmed;
    };
    let open_ticks = fence_prefix_len(first_line);
    if open_ticks < 3 {
        return trimmed;
    }
    let info = &first_line[open_ticks..];
    if !is_wrappable_fence_info(info) {
        return trimmed;
    }
    let Some((middle, last_line)) = after_first.rsplit_once('\n') else {
        return trimmed;
    };
    let close_line = last_line.trim();
    let close_ticks = fence_prefix_len(close_line);
    if close_ticks < open_ticks || close_line.len() != close_ticks {
        return trimmed;
    }
    let mut inner_open: Option<usize> = None;
    for line in middle.lines() {
        let candidate = line.trim_start();
        let ticks = fence_prefix_len(candidate);
        if ticks < 3 {
            continue;
        }
        let rest = candidate[ticks..].trim();
        match inner_open {
            None => {
                if ticks >= open_ticks && rest.is_empty() {
                    return trimmed;
                }
                inner_open = Some(ticks);
            }
            Some(depth) => {
                if ticks >= depth && rest.is_empty() {
                    inner_open = None;
                }
            }
        }
    }
    if inner_open.is_some() {
        return trimmed;
    }
    middle.trim()
}

fn clean_untagged(output: &str) -> &str {
    let trimmed = strip_trailing_close_tag(output);
    let without_preamble = strip_announcing_line(trimmed);
    let unfenced = strip_outer_fence(without_preamble);
    strip_announcing_line(unfenced)
}

/// What the last pair of tags holds, or after the last opening tag when it was never closed;
/// without tags, the answer less stray closing tags, announcing first lines, and outer fences.
pub fn background_text(output: &str) -> &str {
    if let Some(end) = output.rfind(CLOSE)
        && let Some(start) = output[..end].rfind(OPEN)
    {
        return strip_outer_fence(&output[start + OPEN.len()..end]);
    }
    if let Some(start) = output.rfind(OPEN) {
        return strip_outer_fence(strip_trailing_close_tag(&output[start + OPEN.len()..]));
    }
    clean_untagged(output)
}

fn is_substantive_summary_beside_tool_calls(raw: &str, cleaned: &str) -> bool {
    if has_complete_summary(raw) {
        return true;
    }
    let char_count = cleaned.chars().count();
    if char_count < MINIMUM_STRAY_TOOL_SUMMARY_CHARS {
        return false;
    }
    let non_empty_lines = cleaned.lines().filter(|line| !line.trim().is_empty()).count();
    non_empty_lines >= MINIMUM_STRAY_TOOL_SUMMARY_LINES
        || char_count >= ALTERNATE_STRAY_TOOL_SUMMARY_CHARS
}

fn ignored_tool_calls_note(tool_calls: &[aura_model_domain::NormalizedToolCall]) -> String {
    let mut names = Vec::new();
    for call in tool_calls {
        let name = printable_context_text(call.tool_name.trim());
        let name = name.into_owned();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let listed = if names.is_empty() { "unnamed".to_owned() } else { names.join(", ") };
    format!(
        "\n\n[Aura Compaction Note: The compaction step also emitted {} tool call(s) ({listed}) that were ignored and NOT executed because compaction is read-only. No side effects occurred from them; re-issue any needed tool call against current state.]",
        tool_calls.len()
    )
}

/// Only a complete response from the bound summary step may replace history.
pub fn summary_answer(step: ModelStepId, output: &NormalizedModelOutput) -> Result<String, String> {
    if output.model_step_id != step {
        return Err("step_mismatch".into());
    }
    if output.refusal.is_some() {
        return Err("refusal".into());
    }
    let text = output.assistant_blocks.iter().map(|b| b.text.as_str()).collect::<String>();
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let cleaned = background_text(&normalized).trim();
    let has_tool_calls = !output.tool_calls.is_empty();
    let valid_stop = match output.stop_reason {
        NormalizedStopReason::EndTurn | NormalizedStopReason::StopSequence => true,
        NormalizedStopReason::ToolCalls => has_tool_calls,
        NormalizedStopReason::MaxOutputTokens => has_complete_summary(&text),
        _ => false,
    };
    if !valid_stop {
        let stop = serde_json::to_value(output.stop_reason)
            .map_err(|_| "stop_reason.unknown".to_owned())?;
        return Err(format!("stop_reason.{}", stop.as_str().unwrap_or("unknown")));
    }
    if !cleaned.chars().any(|c| c.is_alphanumeric()) {
        if has_tool_calls {
            return Err("tool_calls".into());
        }
        return Err("no_text".into());
    }
    if has_tool_calls {
        if !is_substantive_summary_beside_tool_calls(&text, cleaned) {
            return Err("tool_calls".into());
        }
        let mut combined = cleaned.to_owned();
        combined.push_str(&ignored_tool_calls_note(&output.tool_calls));
        return Ok(printable_context_text(&combined).into_owned());
    }
    Ok(printable_context_text(cleaned).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::{ModelContentBlockId, ToolCallId};
    use aura_model_domain::{
        AssistantContentBlock, ModelRefusal, ModelUsage, NormalizedToolCall, ProviderToolCallId,
        UsageSource,
    };

    fn make_output(
        step: ModelStepId,
        text: &str,
        stop_reason: NormalizedStopReason,
        tool_calls: Vec<NormalizedToolCall>,
    ) -> NormalizedModelOutput {
        NormalizedModelOutput {
            model_step_id: step,
            assistant_blocks: if text.is_empty() {
                vec![]
            } else {
                vec![AssistantContentBlock {
                    block_id: ModelContentBlockId::new(),
                    text: text.to_owned(),
                    provider_reference: None,
                }]
            },
            reasoning_blocks: vec![],
            tool_calls,
            refusal: None,
            stop_reason,
            usage: ModelUsage {
                input_tokens: 1,
                output_tokens: 1,
                total_tokens: 2,
                reasoning_tokens: None,
                cached_input_tokens: None,
                cache_write_tokens: None,
                source: UsageSource::ProviderReported,
            },
            provider_continuation: None,
            provider_request_id: None,
            raw_response_ref: None,
        }
    }

    fn make_call(name: &str, id: &str) -> NormalizedToolCall {
        NormalizedToolCall {
            tool_call_id: ToolCallId::new(),
            provider_call_id: ProviderToolCallId::new(id).expect("call id"),
            tool_name: name.to_owned(),
            arguments_json: "{}".to_owned(),
            position: 0,
        }
    }

    #[test]
    fn accepts_tagless_markdown_and_unclosed_summary_tag_on_end_turn() {
        let step = ModelStepId::new();
        let md = "## Goal\nBuild the app.\n\n## Status\nTests pass.";
        assert_eq!(
            summary_answer(step, &make_output(step, md, NormalizedStopReason::EndTurn, vec![])),
            Ok(md.to_owned())
        );
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, md, NormalizedStopReason::StopSequence, vec![])
            ),
            Ok(md.to_owned())
        );
        let unclosed = format!("<summary>\n{md}");
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, &unclosed, NormalizedStopReason::EndTurn, vec![])
            ),
            Ok(md.to_owned())
        );
        let trailing_close = format!("{md}\n</summary>");
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, &trailing_close, NormalizedStopReason::EndTurn, vec![])
            ),
            Ok(md.to_owned())
        );
    }

    #[test]
    fn strips_outer_markdown_fence_without_corrupting_nested_or_multiple_fences() {
        let inner = "## Summary\n\nRan:\n```bash\ncargo xtask test\n```\nAll passed.";
        let wrapped = format!("```markdown\n{inner}\n```");
        assert_eq!(background_text(&wrapped), inner);

        let with_preamble = format!("以下是摘要：\n```markdown\n{inner}\n```");
        assert_eq!(background_text(&with_preamble), inner);

        let preamble_inside = format!("```md\nHere is the summary:\n{inner}\n```");
        assert_eq!(background_text(&preamble_inside), inner);

        let two_blocks = "```\nfirst\n```\n\nmiddle\n\n```\nsecond\n```";
        assert_eq!(background_text(two_blocks), two_blocks);

        let rust_block = "```rust\nfn main() {}\n```";
        assert_eq!(background_text(rust_block), rust_block);
    }

    #[test]
    fn rejects_max_output_tokens_refusal_provider_incomplete_and_empty_text() {
        let step = ModelStepId::new();
        let body = "## Goal\nSomething valid enough.";
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, body, NormalizedStopReason::MaxOutputTokens, vec![])
            ),
            Err("stop_reason.max_output_tokens".into())
        );
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, body, NormalizedStopReason::ProviderIncomplete, vec![])
            ),
            Err("stop_reason.provider_incomplete".into())
        );
        assert_eq!(
            summary_answer(
                step,
                &make_output(step, "   ... \n ", NormalizedStopReason::EndTurn, vec![])
            ),
            Err("no_text".into())
        );
        let mut refused = make_output(step, body, NormalizedStopReason::EndTurn, vec![]);
        refused.refusal = Some(ModelRefusal { message: "no".into(), provider_code: None });
        assert_eq!(summary_answer(step, &refused), Err("refusal".into()));
    }

    #[test]
    fn stray_tool_calls_reject_short_chatter_and_preserve_substantive_summary_with_note() {
        let step = ModelStepId::new();
        for chatter in ["", "Let me inspect the file first.", "我先读一下配置再继续。"] {
            assert_eq!(
                summary_answer(
                    step,
                    &make_output(
                        step,
                        chatter,
                        NormalizedStopReason::ToolCalls,
                        vec![make_call("fs.read", "call_1")]
                    )
                ),
                Err("tool_calls".into()),
                "chatter={chatter:?}"
            );
        }
        let substantive = "## Confirmed Goal\nUpdate the context compaction parser so tagless Markdown summaries are accepted cleanly without failing on missing closing tags.\n\n## Verified Facts\nAll prior unit tests pass.\n\n## Next Steps\nContinue with live verification.";
        let calls = vec![
            make_call("fs.write", "call_1"),
            make_call("fs.write", "call_2"),
            make_call("shell.exec\u{001b}", "call_3"),
        ];
        let result = summary_answer(
            step,
            &make_output(step, substantive, NormalizedStopReason::ToolCalls, calls),
        )
        .expect("substantive summary beside stray tool calls should be kept");
        assert!(result.starts_with(substantive), "{result}");
        assert!(
            result
                .contains("[Aura Compaction Note: The compaction step also emitted 3 tool call(s)"),
            "{result}"
        );
        assert!(result.contains("fs.write"), "{result}");
        assert!(result.contains(r"shell.exec\u001b"), "{result}");
        assert!(result.contains("NOT executed"), "{result}");
        assert!(result.contains("No side effects occurred"), "{result}");
        assert_eq!(result.matches("fs.write").count(), 1, "tool names are deduplicated: {result}");

        let end_turn_with_call = summary_answer(
            step,
            &make_output(
                step,
                substantive,
                NormalizedStopReason::EndTurn,
                vec![make_call("fs.read", "call_9")],
            ),
        )
        .expect("substantive summary with stray tool call on EndTurn");
        assert!(end_turn_with_call.contains("fs.read"), "{end_turn_with_call}");
    }

    #[test]
    fn escapes_control_characters_in_body() {
        let step = ModelStepId::new();
        let raw = "kept\u{1b}[32m \0 details";
        assert_eq!(
            summary_answer(step, &make_output(step, raw, NormalizedStopReason::EndTurn, vec![])),
            Ok(r"kept\u001b[32m \u0000 details".to_owned())
        );
    }
}
