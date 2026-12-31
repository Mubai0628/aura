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
    let active_fs_read = active_fs_read_images(items, &[], previous);
    project_images(images, &active_fs_read, previous).0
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

    let (kept, omitted) = project_images(candidates, &BTreeSet::new(), None);
    assert_eq!(kept.iter().filter(|image| image.picture.uses_slot()).count(), 8);
    assert_eq!(kept.iter().filter(|image| image.picture.is_user()).count(), 12);
    assert_eq!(omitted.len(), 3);
    assert_eq!(omitted[0].artifact, id);
    assert!(omitted[0].notice().contains("attach this image again"));
}

#[test]
fn omitted_file_images_name_their_original_source_and_the_reopen_tool() {
    let id = ArtifactId::new();
    let replacement = ArtifactId::new();
    let first = fs_read_pic("fixtures/reference.png", id, "img_1", vec![]);
    let event = first.source_event_id();
    let history =
        vec![first, fs_read_pic("fixtures/replacement.png", replacement, "img_2", vec![id])];
    let all = slots(&history, &[])
        .into_iter()
        .flat_map(|slot| match slot {
            Slot::User(_) => vec![],
            Slot::Tool(images) => images,
        })
        .collect();
    let active_fs_read = active_fs_read_images(&history, &[], None);
    let (_, omitted) = project_images(all, &active_fs_read, None);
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
        events: (0..19).map(event).collect(),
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

fn fs_read_pic(
    path: &str,
    id: ArtifactId,
    slot: &str,
    replaced: Vec<ArtifactId>,
) -> LogicalConversationItem {
    result(
        "fs.read",
        json!({
            "path": path,
            "media_type": "image/jpeg",
            "byte_length": 1_200_000,
            "sent_byte_length": 140_000,
            "dimensions": [882, 1568],
            "shown_to_model": true,
            "image_artifact_id": id,
            "image_slot_id": slot,
            "replaced_artifact_ids": replaced,
            "note": "ok"
        }),
        false,
    )
}

#[test]
fn fs_read_keeps_up_to_sixteen_pictures_without_sliding_window_truncation() {
    let fs_ids: Vec<_> = (0..16).map(|_| ArtifactId::new()).collect();
    let shot_ids: Vec<_> = (0..11).map(|_| ArtifactId::new()).collect();
    let mut history: Vec<_> = fs_ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            fs_read_pic(&format!("frames/f{i}.png"), *id, &format!("img_{}", i + 1), vec![])
        })
        .collect();
    history.extend(shot_ids.iter().copied().map(acted));

    // All 16 fs.read pictures stay while 11 screenshots slide to the newest 8.
    let expected = [&fs_ids[..], &shot_ids[3..]].concat();
    assert_eq!(carried(&history), expected);
}

#[test]
fn explicit_fs_read_batch_eviction_overrides_adopted_media_prefix() {
    let ids: Vec<_> = (0..19).map(|_| ArtifactId::new()).collect();
    let mut history: Vec<_> = (0..16)
        .map(|i| {
            fs_read_pic(&format!("frames/f{i}.png"), ids[i], &format!("img_{}", i + 1), vec![])
        })
        .collect();
    let event = |index: usize| crate::agent_application::compaction::event_id(&history[index]);
    let prefix = MediaPrefix {
        events: (0..16).map(event).collect(),
        positions: (0..16).map(|i| ((event(i), ids[i]), i)).collect(),
    };

    // Next step batch-evicts img_1..img_10 and loads 3 new pictures.
    history.push(fs_read_pic("frames/new1.png", ids[16], "img_17", ids[0..10].to_vec()));
    history.push(fs_read_pic("frames/new2.png", ids[17], "img_18", vec![]));
    history.push(fs_read_pic("frames/new3.png", ids[18], "img_19", vec![]));

    let selected: Vec<_> = projected_tool_images(&history, Some(&prefix))
        .into_iter()
        .map(|image| image.artifact)
        .collect();
    assert_eq!(selected, [&ids[10..16], &ids[16..19]].concat());
}

#[test]
fn deferred_fs_read_image_in_previous_prefix_does_not_displace_active_slot() {
    let ids: Vec<_> = (0..17).map(|_| ArtifactId::new()).collect();
    let mut history: Vec<_> = (0..16)
        .map(|i| {
            fs_read_pic(&format!("frames/f{i}.png"), ids[i], &format!("img_{}", i + 1), vec![])
        })
        .collect();
    let event = |index: usize| crate::agent_application::compaction::event_id(&history[index]);
    // Simulate image index 5 having been deferred in the previous snapshot, leaving 15 active.
    let prefix = MediaPrefix {
        events: (0..16).map(event).collect(),
        positions: (0..16)
            .filter(|&i| i != 5)
            .enumerate()
            .map(|(pos, i)| ((event(i), ids[i]), pos))
            .collect(),
    };

    // Next step adds a 17th read into the 16th active slot.
    history.push(fs_read_pic("frames/f16.png", ids[16], "img_17", vec![]));

    let selected: Vec<_> = projected_tool_images(&history, Some(&prefix))
        .into_iter()
        .map(|image| image.artifact)
        .collect();
    let expected: Vec<_> = (0..17).filter(|&i| i != 5).map(|i| ids[i]).collect();
    assert_eq!(selected, expected);
}

fn dummy_shot(image: Image, byte_length: u64) -> Shot {
    Shot {
        attachment: ResolvedModelAttachment {
            snapshot: ModelAttachmentSnapshot {
                source_event_id: image.event,
                artifact_id: image.artifact,
                file_reference_id: None,
                display_name: image.name.clone(),
                media_type: "image/jpeg".into(),
                byte_length,
                content_hash: ContentHash::sha256(b"fixture"),
            },
            bytes: vec![0_u8; 4].into(),
        },
        image,
    }
}

#[test]
fn screenshot_byte_budget_hysteresis_protects_current_user_images_and_emits_notices() {
    let current_user = user_image(true);
    let current_id = current_user.artifact;
    let shot_events: Vec<LogicalConversationItem> =
        (0..4).map(|_| acted(ArtifactId::new())).collect();
    let shot_artifacts: Vec<ArtifactId> = shot_events
        .iter()
        .map(|item| {
            tool_pictures(std::slice::from_ref(item))
                .values()
                .next()
                .expect("img")
                .first()
                .expect("first")
                .artifact
        })
        .collect();
    let event_ids: Vec<EventId> =
        shot_events.iter().map(LogicalConversationItem::source_event_id).collect();
    let event_of = |i: usize| event_ids[i];

    let mut shots = vec![
        dummy_shot(current_user, 2 * 1024 * 1024),
        dummy_shot(
            Image {
                event: event_of(0),
                artifact: shot_artifacts[0],
                name: "s0.jpg".into(),
                picture: Picture::Screenshot { capture: "computer.screenshot" },
            },
            600 * 1024,
        ),
        dummy_shot(
            Image {
                event: event_of(1),
                artifact: shot_artifacts[1],
                name: "s1.jpg".into(),
                picture: Picture::Screenshot { capture: "computer.screenshot" },
            },
            600 * 1024,
        ),
        dummy_shot(
            Image {
                event: event_of(2),
                artifact: shot_artifacts[2],
                name: "s2.jpg".into(),
                picture: Picture::Screenshot { capture: "computer.screenshot" },
            },
            400 * 1024,
        ),
        dummy_shot(
            Image {
                event: event_of(3),
                artifact: shot_artifacts[3],
                name: "s3.jpg".into(),
                picture: Picture::Screenshot { capture: "computer.screenshot" },
            },
            300 * 1024,
        ),
    ];
    let mut omitted = Vec::new();
    enforce_slot_byte_budget(&mut shots, &mut omitted);

    assert!(shots.iter().any(|s| s.image.artifact == current_id));
    assert_eq!(shots.iter().filter(|s| s.image.picture.uses_slot()).count(), 2);
    assert_eq!(
        omitted.iter().map(|i| i.artifact).collect::<Vec<_>>(),
        vec![shot_artifacts[0], shot_artifacts[1]]
    );

    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("preparation input");
    input.recent_history_items = shot_events;
    let projection =
        Screenshots { omitted, ..Screenshots::default() }.attach(&mut input, &BTreeSet::new());
    assert!(projection.notices.contains_key(&event_of(0)));
    assert!(projection.notices.contains_key(&event_of(1)));
}

#[test]
fn pending_current_user_event_evicts_turn_one_fs_read_image() {
    let img_a = ArtifactId::new();
    let img_b = ArtifactId::new();
    let turn1_user = LogicalConversationItem::User {
        source_event_id: EventId::new(),
        content: "turn 1".into(),
        content_hash: ContentHash::sha256(b"turn 1"),
    };
    let turn2_user = LogicalConversationItem::User {
        source_event_id: EventId::new(),
        content: "turn 2".into(),
        content_hash: ContentHash::sha256(b"turn 2"),
    };
    let read_a = fs_read_pic("img_a.png", img_a, "img_1", vec![]);
    let read_b = fs_read_pic("img_b.png", img_b, "img_2", vec![]);
    let ev_a = read_a.source_event_id();
    let ev_b = read_b.source_event_id();
    let items = vec![turn1_user, read_a, turn2_user, read_b];
    let pending_turn3 = EventId::new();

    let active = active_fs_read_images(&items, &[pending_turn3], None);
    assert!(!active.contains(&(ev_a, img_a)));
    assert!(active.contains(&(ev_b, img_b)));
}
