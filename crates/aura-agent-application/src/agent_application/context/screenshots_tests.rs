//! Which of the history's screenshots a request carries as the history grows.
use super::*;
use aura_tool_contract::{ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1};
use serde_json::json;

fn projected_tool_images(
    items: &[LogicalConversationItem],
    previous: Option<&MediaPrefix>,
) -> Vec<Image> {
    let images = slots(items, &[])
        .into_iter()
        .flat_map(|slot| match slot {
            Slot::User(_) => vec![],
            Slot::Tool(images) => images,
        })
        .collect();
    project_images(images, previous).0
}

fn user_image(current: bool) -> Image {
    Image {
        event: EventId::new(),
        artifact: ArtifactId::new(),
        name: "submitted.png".into(),
        picture: Picture::User { current },
    }
}

#[test]
fn older_user_images_share_the_quota_while_current_ones_stay() {
    let older = user_image(false);
    let id = older.artifact;
    let mut candidates = vec![older];
    candidates.extend((0..10).map(|_| Image {
        event: EventId::new(),
        artifact: ArtifactId::new(),
        name: "tool.png".into(),
        picture: Picture::Screenshot { capture: "computer.screenshot" },
    }));
    candidates.extend((0..12).map(|_| user_image(true)));

    let (kept, omitted) = project_images(candidates, None);
    assert_eq!(kept.iter().filter(|image| image.picture.uses_slot()).count(), 8);
    assert_eq!(kept.iter().filter(|image| image.picture.is_user()).count(), 12);
    assert_eq!(omitted.len(), 3);
    assert_eq!(omitted[0].artifact, id);
    assert!(omitted[0].notice().contains("attach this image again"));
}

#[test]
fn omitted_file_images_name_their_original_source_and_the_reopen_tool() {
    let id = ArtifactId::new();
    let first = result(
        "fs.read",
        json!({
            "image_artifact_id": id, "shown_to_model": true, "path": "fixtures/reference.png",
        }),
        false,
    );
    let event = first.source_event_id();
    let mut history = vec![first];
    history.extend((0..10).map(|_| acted(ArtifactId::new())));
    let all = slots(&history, &[])
        .into_iter()
        .flat_map(|slot| match slot {
            Slot::User(_) => vec![],
            Slot::Tool(images) => images,
        })
        .collect();
    let (_, omitted) = project_images(all, None);
    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("preparation input");
    input.recent_history_items = history;
    let screenshots = Screenshots { omitted, ..Screenshots::default() };
    let projection = screenshots.attach(&mut input, &BTreeSet::new());
    let note = projection.notices.get(&event).expect("notice belongs to the original event");
    assert_eq!(note.len(), 1);
    assert!(note[0].contains("reference.png"));
    assert!(note[0].contains(&id.to_string()));
    assert!(note[0].contains("Use fs.read with path \"fixtures/reference.png\""));
    assert!(!note[0].contains('\n'));
}

fn result(tool: &str, value: serde_json::Value, is_error: bool) -> LogicalConversationItem {
    let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
        payload: ModelVisibleToolSuccessPayloadV1::StructuredJson { value },
    };
    let content = json!({ "outcome": outcome }).to_string();
    LogicalConversationItem::ToolResult {
        source_event_id: EventId::new(),
        tool_call_id: ToolCallId::new(),
        tool_name: tool.to_owned(),
        content_hash: ContentHash::sha256(content.as_bytes()),
        content,
        is_error,
    }
}

/// A computer call's result, which carries the screenshot it took after acting.
fn acted(id: ArtifactId) -> LogicalConversationItem {
    result(
        "computer.act",
        json!({"screenshot": {"image_artifact_id": id, "width": 1280, "height": 768, "shown_to_model": true}}),
        false,
    )
}

fn carried(items: &[LogicalConversationItem]) -> Vec<ArtifactId> {
    projected_tool_images(items, None).into_iter().map(|image| image.artifact).collect()
}

#[test]
fn older_screenshots_leave_the_request_three_at_a_time() {
    let ids = (0..20).map(|_| ArtifactId::new()).collect::<Vec<_>>();
    let history = ids.iter().copied().map(acted).collect::<Vec<_>>();
    for (count, newest) in
        [(1, 1), (8, 8), (9, 9), (10, 10), (11, 8), (12, 9), (13, 10), (14, 8), (20, 8)]
    {
        assert_eq!(
            carried(&history[..count]),
            ids[count - newest..count],
            "{count} screenshots in the history"
        );
    }
}

#[test]
fn a_new_screenshot_changes_the_older_part_of_the_request_once_per_three() {
    let ids = (0..20).map(|_| ArtifactId::new()).collect::<Vec<_>>();
    let mut history = Vec::new();
    let mut previous = Vec::new();
    let mut removals = Vec::new();
    for (count, id) in ids.iter().copied().enumerate() {
        history.push(acted(id));
        let now = carried(&history);
        // A screenshot that leaves the request changes it where its result is.
        if previous.iter().any(|id| !now.contains(id)) {
            removals.push(count + 1);
        }
        previous = now;
    }
    assert_eq!(removals, [11, 14, 17, 20]);
}

#[test]
fn an_adopted_twenty_image_prefix_evicts_in_batches() {
    let images: Vec<_> = (0..20).map(|_| ArtifactId::new()).collect();
    let history: Vec<_> = images.iter().copied().map(acted).collect();
    let event = |index: usize| crate::agent_application::compaction::event_id(&history[index]);
    let prefix = MediaPrefix {
        positions: (0..19).map(|index| ((event(index), images[index]), index)).collect(),
    };
    let selected = |items| {
        projected_tool_images(items, Some(&prefix))
            .into_iter()
            .map(|image| image.artifact)
            .collect::<Vec<_>>()
    };
    assert_eq!(selected(history.as_slice()), images[12..]);
    assert_eq!(selected(&history[3..]), images[12..]);
}

#[test]
fn screenshots_the_model_did_not_see_or_that_failed_do_not_count() {
    let ids = (0..6).map(|_| ArtifactId::new()).collect::<Vec<_>>();
    let mut history = ids[..4].iter().copied().map(acted).collect::<Vec<_>>();
    history.push(result(
        "computer.screenshot",
        json!({"image_artifact_id": ids[4], "width": 1280, "height": 768, "shown_to_model": false}),
        false,
    ));
    history.push(result(
        "browser.screenshot",
        json!({"image_artifact_id": ids[5], "shown_to_model": true}),
        true,
    ));
    assert_eq!(carried(&history), ids[..4], "four seen screenshots are all carried");
}

#[test]
fn the_latest_video_frames_keep_their_place_among_many_screenshots() {
    let shots = (0..8).map(|_| ArtifactId::new()).collect::<Vec<_>>();
    let frames = (0..2).map(|_| ArtifactId::new()).collect::<Vec<_>>();
    let mut history = shots[..4].iter().copied().map(acted).collect::<Vec<_>>();
    history.push(result(
        "media.frames",
        json!({
            "frames": frames.iter().enumerate().map(|(i, id)| json!({"requested_time": i, "actual_time": i, "image_artifact_id": id})).collect::<Vec<_>>(),
            "sheet_artifact_id": null,
            "shown_to_model": true,
            "note": "",
        }),
        false,
    ));
    history.extend(shots[4..].iter().copied().map(acted));
    let expected = [&shots[..4], &frames[..], &shots[4..]].concat();
    assert_eq!(carried(&history), expected);
}

/// A picture of a message the request carries that could not be read is named, so the model is
/// told it was not sent; one of a message the request no longer carries is not.
#[test]
fn unread_pictures_of_the_carried_messages_are_named() {
    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("a preparation input");
    let message = *current_messages(&input.trigger).first().expect("the step's own message");
    let pictures = Screenshots {
        unread: vec![(message, "plan.png".to_owned()), (EventId::new(), "gone.png".to_owned())],
        ..Screenshots::default()
    };
    assert_eq!(pictures.attach(&mut input, &BTreeSet::new()).unread, ["plan.png"]);
    assert!(input.attachments.is_empty(), "nothing unread is attached");
}
