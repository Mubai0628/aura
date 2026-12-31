//! Model image capability and deterministic `fs.read` image pool projection.
//!
//! Both tool execution (`fs.read` slot accounting) and context preparation (`screenshots.rs`)
//! share [`project_fs_read_pool`] so the model's visible `image_pool` status always matches the
//! exact set of `fs.read` pictures attached to the next request.
use std::collections::{BTreeMap, BTreeSet};

use aura_context_domain::ContextProjectionSnapshot;
use aura_domain_common::{ArtifactId, ContentHash, EventId, ModelStepId};
use aura_model_domain::LogicalConversationItem;
use aura_tool_contract::{ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1};
use aura_workspace_domain::{
    AgentFilePictureResult, AgentImagePoolEntry, AgentImagePoolStatus, MAX_FS_READ_IMAGE_SLOTS,
};

use super::*;

/// Maximum number of subsequent user turns an `fs.read` picture may remain attached.
pub const FS_READ_IMAGE_MAX_AGE_USER_TURNS: usize = 2;
/// High watermark for prior-turn `fs.read` image bytes before batch eviction begins.
pub const FS_READ_IMAGE_POOL_HIGH_BYTES: u64 = 1_536 * 1024;
/// Low watermark targeted when batch-evicting prior-turn `fs.read` images.
pub const FS_READ_IMAGE_POOL_LOW_BYTES: u64 = 768 * 1024;
/// Minimum active `fs.read` slots retained by the prior-turn byte-budget rule.
pub const FS_READ_IMAGE_POOL_MIN_KEEP: usize = 4;

/// One active `fs.read` picture currently occupying a slot in context.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsReadImageSlot {
    pub slot_id: String,
    pub source_event_id: EventId,
    pub artifact_id: ArtifactId,
    pub path: String,
    pub dim: String,
    pub kb: u32,
    pub byte_length: u64,
    pub content_hash: Option<ContentHash>,
}

/// Deterministic projection of active `fs.read` images after applying explicit replacements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsReadImagePoolState {
    pub slots: Vec<FsReadImageSlot>,
    pub evicted: BTreeSet<ArtifactId>,
    pub next_slot_number: u32,
}

impl Default for FsReadImagePoolState {
    fn default() -> Self {
        Self { slots: Vec::new(), evicted: BTreeSet::new(), next_slot_number: 1 }
    }
}

impl FsReadImagePoolState {
    /// Maximum slot count permitted in the `fs.read` pool.
    #[must_use]
    pub const fn limit() -> u32 {
        MAX_FS_READ_IMAGE_SLOTS
    }

    /// Number of currently occupied slots.
    #[must_use]
    pub fn used(&self) -> u32 {
        u32::try_from(self.slots.len()).unwrap_or(u32::MAX)
    }

    /// Number of remaining free slots.
    #[must_use]
    pub fn remaining(&self) -> u32 {
        Self::limit().saturating_sub(self.used())
    }

    /// Allocates the next monotonically increasing short handle (`img_1`, `img_2`, ...).
    pub fn allocate_slot_id(&mut self) -> String {
        let id = format!("img_{}", self.next_slot_number);
        self.next_slot_number = self.next_slot_number.saturating_add(1);
        id
    }

    /// Looks up an active slot with identical normalized content hash for deduplication.
    #[must_use]
    pub fn find_by_content_hash(&self, hash: &ContentHash) -> Option<&FsReadImageSlot> {
        self.slots.iter().find(|slot| slot.content_hash.as_ref() == Some(hash))
    }

    /// Releases active slots named by `selectors` (short IDs such as `"img_1"`, `"all"`, or a
    /// uniquely matching path). Returns `(evicted_artifact_ids, unmatched_selectors)`.
    pub fn evict(&mut self, selectors: &[String]) -> (Vec<ArtifactId>, Vec<String>) {
        let mut removed = Vec::new();
        let mut unmatched = Vec::new();
        for raw in selectors {
            let selector = raw.trim();
            if selector.is_empty() {
                continue;
            }
            if selector.eq_ignore_ascii_case("all") {
                for slot in self.slots.drain(..) {
                    self.evicted.insert(slot.artifact_id);
                    removed.push(slot.artifact_id);
                }
                continue;
            }
            if let Some(pos) =
                self.slots.iter().position(|slot| slot.slot_id.eq_ignore_ascii_case(selector))
            {
                let slot = self.slots.remove(pos);
                self.evicted.insert(slot.artifact_id);
                removed.push(slot.artifact_id);
                continue;
            }
            let matching_paths: Vec<usize> = self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(idx, slot)| (slot.path == selector).then_some(idx))
                .collect();
            if matching_paths.len() == 1 {
                let slot = self.slots.remove(matching_paths[0]);
                self.evicted.insert(slot.artifact_id);
                removed.push(slot.artifact_id);
            } else if !unmatched.iter().any(|seen| seen == selector) {
                unmatched.push(selector.to_owned());
            }
        }
        (removed, unmatched)
    }

    /// Builds the compact structured pool status returned to the model.
    #[must_use]
    pub fn status(&self) -> AgentImagePoolStatus {
        let used = self.used();
        AgentImagePoolStatus {
            limit: Self::limit(),
            used,
            remaining: Self::limit().saturating_sub(used),
            items: self
                .slots
                .iter()
                .map(|slot| AgentImagePoolEntry {
                    id: slot.slot_id.clone(),
                    path: slot.path.clone(),
                    dim: slot.dim.clone(),
                    kb: slot.kb,
                })
                .collect(),
        }
    }
}

/// False for a step without a snapshot, or one frozen before images were sent.
pub fn step_takes_images(db: &Connection, step: ModelStepId) -> StoreResult<bool> {
    let image_input: Option<i64> = db
        .query_row(
            "SELECT json_extract(s.payload,'$.request_options.image_input') FROM model_steps m \
             JOIN model_execution_snapshots s ON s.id=m.snapshot_id WHERE m.id=?1",
            [step.to_string()],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(image_input == Some(1))
}

/// Loads the active `fs.read` image pool from the frozen context snapshot of `step`.
///
/// Returns an empty pool when the step has no persisted context snapshot.
pub fn step_fs_read_image_pool(
    db: &Connection,
    step: ModelStepId,
) -> StoreResult<FsReadImagePoolState> {
    let raw: Option<String> = db
        .query_row(
            "SELECT c.payload FROM model_steps m \
             JOIN model_execution_snapshots s ON s.id=m.snapshot_id \
             JOIN context_snapshots c ON c.id=json_extract(s.payload,'$.context_snapshot_id') \
             WHERE m.id=?1",
            [step.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else {
        return Ok(FsReadImagePoolState::default());
    };
    let snapshot: ContextProjectionSnapshot = record::decode(&raw)?;
    let active_attachments: BTreeMap<ArtifactId, ContentHash> = snapshot
        .attachments
        .iter()
        .map(|att| (att.artifact_id, att.content_hash.clone()))
        .collect();
    Ok(project_fs_read_pool(&snapshot.conversation_items, Some(&active_attachments)))
}

/// Parses an `fs.read` picture result out of a persisted model-visible tool result envelope.
///
/// Adopted history items may carry an image-omission notice after the structured JSON envelope, so
/// only the leading JSON document is deserialized.
#[must_use]
pub fn parse_fs_read_picture_result(content: &str) -> Option<AgentFilePictureResult> {
    let mut view: serde_json::Value =
        serde_json::Deserializer::from_str(content).into_iter().next()?.ok()?;
    let outcome: ModelVisibleToolResultOutcomeV1 =
        serde_json::from_value(view.get_mut("outcome")?.take()).ok()?;
    let ModelVisibleToolResultOutcomeV1::Succeeded {
        payload: ModelVisibleToolSuccessPayloadV1::StructuredJson { value },
    } = outcome
    else {
        return None;
    };
    serde_json::from_value(value).ok()
}

/// Deterministically replays `fs.read` picture results in `items` (oldest to newest) to compute
/// the active 16-slot image pool and all explicitly evicted artifact IDs.
///
/// When `active_attachments` is provided (from a frozen context snapshot), entries that were
/// previously omitted (for example by budget deferral) are excluded and remaining slots receive
/// their verified content hash for deduplication.
#[must_use]
pub fn project_fs_read_pool(
    items: &[LogicalConversationItem],
    active_attachments: Option<&BTreeMap<ArtifactId, ContentHash>>,
) -> FsReadImagePoolState {
    project_fs_read_pool_inner(items, active_attachments, 0, |_, _| true)
}

/// Replays `fs.read` picture results while skipping historical entries previously omitted from an
/// adopted context snapshot (for example after budget recovery deferred an image).
#[must_use]
pub fn project_fs_read_pool_admitting(
    items: &[LogicalConversationItem],
    admits: impl Fn(EventId, ArtifactId) -> bool,
) -> FsReadImagePoolState {
    project_fs_read_pool_inner(items, None, 0, admits)
}

/// Replays `fs.read` picture results while accounting for pending user turns not yet
/// appended to `items` (such as the current step's trigger message).
#[must_use]
pub fn project_fs_read_pool_for_turn(
    items: &[LogicalConversationItem],
    extra_user_turns: usize,
    admits: impl Fn(EventId, ArtifactId) -> bool,
) -> FsReadImagePoolState {
    project_fs_read_pool_inner(items, None, extra_user_turns, admits)
}

fn project_fs_read_pool_inner(
    items: &[LogicalConversationItem],
    active_attachments: Option<&BTreeMap<ArtifactId, ContentHash>>,
    extra_user_turns: usize,
    admits: impl Fn(EventId, ArtifactId) -> bool,
) -> FsReadImagePoolState {
    let mut state = FsReadImagePoolState::default();
    let mut user_turns = 0_usize;
    let mut slot_turns = Vec::<usize>::new();
    for item in items {
        if matches!(item, LogicalConversationItem::User { .. }) {
            user_turns = user_turns.saturating_add(1);
            continue;
        }
        let LogicalConversationItem::ToolResult {
            source_event_id,
            tool_name,
            content,
            is_error,
            ..
        } = item
        else {
            continue;
        };
        if tool_name != "fs.read" || *is_error {
            continue;
        }
        let Some(picture) = parse_fs_read_picture_result(content) else {
            continue;
        };
        if !picture.replaced_artifact_ids.is_empty() {
            let replaced: BTreeSet<ArtifactId> =
                picture.replaced_artifact_ids.iter().copied().collect();
            state.evicted.extend(replaced.iter().copied());
            let mut kept_slots = Vec::with_capacity(state.slots.len());
            let mut kept_turns = Vec::with_capacity(slot_turns.len());
            for (slot, turn) in state.slots.drain(..).zip(slot_turns.drain(..)) {
                if !replaced.contains(&slot.artifact_id) {
                    kept_slots.push(slot);
                    kept_turns.push(turn);
                }
            }
            state.slots = kept_slots;
            slot_turns = kept_turns;
        }
        if let Some(slot_id) = picture.image_slot_id.as_deref()
            && let Some(num) = parse_slot_number(slot_id)
        {
            state.next_slot_number = state.next_slot_number.max(num.saturating_add(1));
        }
        if !picture.shown_to_model {
            continue;
        }
        let Some(artifact_id) = picture.image_artifact_id else {
            continue;
        };
        if !admits(*source_event_id, artifact_id) {
            continue;
        }
        if state.slots.iter().any(|slot| slot.artifact_id == artifact_id) {
            continue;
        }
        let content_hash = match active_attachments {
            Some(map) => match map.get(&artifact_id) {
                Some(hash) => Some(hash.clone()),
                None => continue,
            },
            None => None,
        };
        let slot_id = match picture.image_slot_id {
            Some(id) if !id.trim().is_empty() => {
                if let Some(num) = parse_slot_number(&id) {
                    state.next_slot_number = state.next_slot_number.max(num.saturating_add(1));
                }
                id
            }
            _ => state.allocate_slot_id(),
        };
        let dim = match picture.dimensions {
            Some([w, h]) => format!("{w}x{h}"),
            None => "unknown".to_owned(),
        };
        let bytes = picture.sent_byte_length.unwrap_or(picture.byte_length);
        let kb = u32::try_from(bytes.div_ceil(1024)).unwrap_or(u32::MAX);
        state.slots.push(FsReadImageSlot {
            slot_id,
            source_event_id: *source_event_id,
            artifact_id,
            path: picture.path,
            dim,
            kb,
            byte_length: bytes,
            content_hash,
        });
        slot_turns.push(user_turns);
    }
    let max_slots = MAX_FS_READ_IMAGE_SLOTS as usize;
    if state.slots.len() > max_slots {
        let excess = state.slots.len() - max_slots;
        state.slots.drain(..excess);
        slot_turns.drain(..excess);
    }
    let current_turn = user_turns.saturating_add(extra_user_turns);
    // Evict images read at least two user turns ago so stale frames stop bloating every request.
    let mut fresh_slots = Vec::with_capacity(state.slots.len());
    let mut fresh_turns = Vec::with_capacity(slot_turns.len());
    for (slot, added_turn) in state.slots.drain(..).zip(slot_turns.drain(..)) {
        if current_turn.saturating_sub(added_turn) >= FS_READ_IMAGE_MAX_AGE_USER_TURNS {
            state.evicted.insert(slot.artifact_id);
        } else {
            fresh_slots.push(slot);
            fresh_turns.push(added_turn);
        }
    }
    state.slots = fresh_slots;
    slot_turns = fresh_turns;
    // Apply byte-budget hysteresis only to prior-turn images so current-turn reads retain the
    // full slot pool without churning within an active turn.
    let mut total_bytes: u64 =
        state.slots.iter().fold(0_u64, |acc, slot| acc.saturating_add(slot.byte_length));
    if total_bytes > FS_READ_IMAGE_POOL_HIGH_BYTES
        && state.slots.len() > FS_READ_IMAGE_POOL_MIN_KEEP
    {
        while total_bytes > FS_READ_IMAGE_POOL_LOW_BYTES
            && state.slots.len() > FS_READ_IMAGE_POOL_MIN_KEEP
        {
            let Some(index) = slot_turns.iter().position(|&added_turn| added_turn < current_turn)
            else {
                break;
            };
            let removed = state.slots.remove(index);
            slot_turns.remove(index);
            total_bytes = total_bytes.saturating_sub(removed.byte_length);
            state.evicted.insert(removed.artifact_id);
        }
    }
    state
}

fn parse_slot_number(slot_id: &str) -> Option<u32> {
    slot_id.strip_prefix("img_")?.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::ToolCallId;
    use serde_json::json;

    fn fs_read_picture_item(picture: AgentFilePictureResult) -> LogicalConversationItem {
        let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
            payload: ModelVisibleToolSuccessPayloadV1::StructuredJson {
                value: serde_json::to_value(picture).expect("serialize picture"),
            },
        };
        let content = json!({ "outcome": outcome }).to_string();
        LogicalConversationItem::ToolResult {
            source_event_id: EventId::new(),
            tool_call_id: ToolCallId::new(),
            tool_name: "fs.read".to_owned(),
            content_hash: ContentHash::sha256(content.as_bytes()),
            content,
            is_error: false,
        }
    }

    fn picture(
        path: &str,
        id: ArtifactId,
        slot: Option<&str>,
        replaced: Vec<ArtifactId>,
    ) -> AgentFilePictureResult {
        AgentFilePictureResult {
            path: path.to_owned(),
            media_type: "image/jpeg".to_owned(),
            byte_length: 1_000_000,
            sent_byte_length: Some(150_000),
            dimensions: Some([882, 1568]),
            shown_to_model: true,
            image_artifact_id: Some(id),
            image_slot_id: slot.map(str::to_owned),
            replaced_artifact_ids: replaced,
            image_pool: None,
            note: String::new(),
        }
    }

    #[test]
    fn replays_slots_and_applies_batch_evictions() {
        let ids: Vec<ArtifactId> = (0..18).map(|_| ArtifactId::new()).collect();
        let mut items: Vec<LogicalConversationItem> = (0..16)
            .map(|i| {
                fs_read_picture_item(picture(
                    &format!("frames/f{i}.png"),
                    ids[i],
                    Some(&format!("img_{}", i + 1)),
                    Vec::new(),
                ))
            })
            .collect();
        let full = project_fs_read_pool(&items, None);
        assert_eq!(full.used(), 16);
        assert_eq!(full.remaining(), 0);
        assert_eq!(full.next_slot_number, 17);

        // Batch-evict img_1..img_10 while loading f16 and f17.
        items.push(fs_read_picture_item(picture(
            "frames/f16.png",
            ids[16],
            Some("img_17"),
            ids[0..10].to_vec(),
        )));
        items.push(fs_read_picture_item(picture(
            "frames/f17.png",
            ids[17],
            Some("img_18"),
            Vec::new(),
        )));
        let after = project_fs_read_pool(&items, None);
        assert_eq!(after.used(), 8);
        assert_eq!(after.remaining(), 8);
        assert_eq!(
            after.slots.iter().map(|s| s.artifact_id).collect::<Vec<_>>(),
            [&ids[10..16], &ids[16..18]].concat()
        );
        for evicted in &ids[0..10] {
            assert!(after.evicted.contains(evicted));
        }
    }

    #[test]
    fn evict_supports_all_short_id_and_unique_path() {
        let mut pool = FsReadImagePoolState::default();
        let a = ArtifactId::new();
        let b = ArtifactId::new();
        let c = ArtifactId::new();
        for (id, slot, path) in
            [(a, "img_1", "a.png"), (b, "img_2", "b.png"), (c, "img_3", "c.png")]
        {
            pool.slots.push(FsReadImageSlot {
                slot_id: slot.to_owned(),
                source_event_id: EventId::new(),
                artifact_id: id,
                path: path.to_owned(),
                dim: "800x600".to_owned(),
                kb: 100,
                byte_length: 100 * 1024,
                content_hash: None,
            });
        }
        let (removed, unmatched) = pool.evict(&["img_1".into(), "b.png".into(), "img_99".into()]);
        assert_eq!(removed, vec![a, b]);
        assert_eq!(unmatched, vec!["img_99".to_owned()]);
        assert_eq!(pool.slots.len(), 1);

        let (all_removed, none_unmatched) = pool.evict(&["all".into()]);
        assert_eq!(all_removed, vec![c]);
        assert!(none_unmatched.is_empty());
        assert!(pool.slots.is_empty());
    }

    #[test]
    fn parses_picture_result_when_adopted_content_carries_trailing_notice() {
        let id = ArtifactId::new();
        let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
            payload: ModelVisibleToolSuccessPayloadV1::StructuredJson {
                value: serde_json::to_value(picture("frames/a.png", id, Some("img_1"), vec![]))
                    .expect("serialize picture"),
            },
        };
        let content = format!(
            "{}\n[Image omitted from this request. Name \"a.png\", artifact ID {id}.]",
            json!({ "outcome": outcome })
        );
        let parsed = parse_fs_read_picture_result(&content).expect("leading json parses");
        assert_eq!(parsed.image_artifact_id, Some(id));
        assert_eq!(parsed.image_slot_id.as_deref(), Some("img_1"));
    }

    fn user_turn(text: &str) -> LogicalConversationItem {
        LogicalConversationItem::User {
            source_event_id: EventId::new(),
            content_hash: ContentHash::sha256(text.as_bytes()),
            content: text.to_owned(),
        }
    }

    fn sized_picture(path: &str, id: ArtifactId, slot: &str, bytes: u64) -> AgentFilePictureResult {
        AgentFilePictureResult {
            sent_byte_length: Some(bytes),
            ..picture(path, id, Some(slot), vec![])
        }
    }

    #[test]
    fn evicts_images_older_than_two_user_turns_and_keeps_recent_turns() {
        let ids: Vec<ArtifactId> = (0..3).map(|_| ArtifactId::new()).collect();
        let items = vec![
            user_turn("turn 1"),
            fs_read_picture_item(sized_picture("a.png", ids[0], "img_1", 100_000)),
            user_turn("turn 2"),
            fs_read_picture_item(sized_picture("b.png", ids[1], "img_2", 100_000)),
            user_turn("turn 3"),
            fs_read_picture_item(sized_picture("c.png", ids[2], "img_3", 100_000)),
        ];
        let state = project_fs_read_pool(&items, None);
        assert!(state.evicted.contains(&ids[0]));
        assert_eq!(
            state.slots.iter().map(|s| s.artifact_id).collect::<Vec<_>>(),
            vec![ids[1], ids[2]]
        );
    }

    #[test]
    fn byte_budget_hysteresis_evicts_only_prior_turn_images_when_over_high_watermark() {
        let prior: Vec<ArtifactId> = (0..4).map(|_| ArtifactId::new()).collect();
        let current: Vec<ArtifactId> = (0..2).map(|_| ArtifactId::new()).collect();

        // Between 768 KiB and 1.5 MiB: no eviction occurs.
        let within = vec![
            user_turn("turn 1"),
            fs_read_picture_item(sized_picture("p0.png", prior[0], "img_1", 300 * 1024)),
            fs_read_picture_item(sized_picture("p1.png", prior[1], "img_2", 300 * 1024)),
            fs_read_picture_item(sized_picture("p2.png", prior[2], "img_3", 300 * 1024)),
            user_turn("turn 2"),
            fs_read_picture_item(sized_picture("c0.png", current[0], "img_4", 300 * 1024)),
        ];
        let state = project_fs_read_pool(&within, None);
        assert_eq!(state.slots.len(), 4);
        assert!(state.evicted.is_empty());

        // Over 1.5 MiB: oldest prior-turn slots batch-evict down to <= 768 KiB (keeping min 4).
        let over = vec![
            user_turn("turn 1"),
            fs_read_picture_item(sized_picture("p0.png", prior[0], "img_1", 400 * 1024)),
            fs_read_picture_item(sized_picture("p1.png", prior[1], "img_2", 400 * 1024)),
            fs_read_picture_item(sized_picture("p2.png", prior[2], "img_3", 400 * 1024)),
            fs_read_picture_item(sized_picture("p3.png", prior[3], "img_4", 400 * 1024)),
            user_turn("turn 2"),
            fs_read_picture_item(sized_picture("c0.png", current[0], "img_5", 250 * 1024)),
            fs_read_picture_item(sized_picture("c1.png", current[1], "img_6", 250 * 1024)),
        ];
        let state = project_fs_read_pool(&over, None);
        assert_eq!(state.slots.len(), 4);
        assert!(state.evicted.contains(&prior[0]));
        assert!(state.evicted.contains(&prior[1]));
        assert!(state.slots.iter().any(|s| s.artifact_id == current[0]));
        assert!(state.slots.iter().any(|s| s.artifact_id == current[1]));

        // Current-turn images alone stay intact even above 1.5 MiB.
        let same_turn: Vec<LogicalConversationItem> = std::iter::once(user_turn("turn 1"))
            .chain((0..6).map(|i| {
                fs_read_picture_item(sized_picture(
                    &format!("s{i}.png"),
                    ArtifactId::new(),
                    &format!("img_{}", i + 1),
                    400 * 1024,
                ))
            }))
            .collect();
        let state = project_fs_read_pool(&same_turn, None);
        assert_eq!(state.slots.len(), 6);
        assert!(state.evicted.is_empty());
    }

    #[test]
    fn pending_turn_counts_for_age_expiry_and_prior_turn_byte_budget() {
        let a = ArtifactId::new();
        let b = ArtifactId::new();
        let items = vec![
            user_turn("turn 1"),
            fs_read_picture_item(sized_picture("a.png", a, "img_1", 100_000)),
            user_turn("turn 2"),
            fs_read_picture_item(sized_picture("b.png", b, "img_2", 100_000)),
        ];
        // Without the pending Turn 3 message, Turn 1 image is still only 1 turn old.
        let without_pending = project_fs_read_pool_for_turn(&items, 0, |_, _| true);
        assert_eq!(without_pending.slots.len(), 2);
        // With Turn 3 pending, Turn 1 image is 2 turns old and is evicted immediately.
        let with_pending = project_fs_read_pool_for_turn(&items, 1, |_, _| true);
        assert!(with_pending.evicted.contains(&a));
        assert_eq!(with_pending.slots.iter().map(|s| s.artifact_id).collect::<Vec<_>>(), vec![b]);

        // On Turn 2 Step 1, Turn 1 images over 1.5 MiB become prior-turn and trigger hysteresis.
        let prior: Vec<ArtifactId> = (0..6).map(|_| ArtifactId::new()).collect();
        let turn1_heavy: Vec<LogicalConversationItem> = std::iter::once(user_turn("turn 1"))
            .chain(prior.iter().enumerate().map(|(i, &id)| {
                fs_read_picture_item(sized_picture(
                    &format!("h{i}.png"),
                    id,
                    &format!("img_{}", i + 1),
                    350 * 1024,
                ))
            }))
            .collect();
        let still_turn1 = project_fs_read_pool_for_turn(&turn1_heavy, 0, |_, _| true);
        assert_eq!(still_turn1.slots.len(), 6);
        assert!(still_turn1.evicted.is_empty());

        let turn2_step1 = project_fs_read_pool_for_turn(&turn1_heavy, 1, |_, _| true);
        assert_eq!(turn2_step1.slots.len(), 4);
        assert!(turn2_step1.evicted.contains(&prior[0]));
        assert!(turn2_step1.evicted.contains(&prior[1]));
    }
}
