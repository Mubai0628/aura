//! `fs.read` of a picture. A PNG, JPEG, GIF or WebP file is normalized (scaled and compressed)
//! before being sent to a model that takes images, sharing a 16-slot `fs.read` context pool until
//! compaction. Original files on disk are never modified.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use aura_domain_common::{
    AgentRunId, ArtifactId, ContentHash, EventId, ModelStepId, SessionId, ToolBatchId, UtcTimestamp,
};
use aura_image_norm::{ImageNormError, MAX_INPUT_IMAGE_BYTES, NormalizedImage};
use aura_persistence_v2::V2Store;
use aura_persistence_v2::model::images::{
    FsReadImagePoolState, FsReadImageSlot, step_fs_read_image_pool, step_takes_images,
};
use aura_workspace_domain::{
    AgentFilePictureResult, AgentFileReadInput, AgentImagePoolStatus, MAX_FS_READ_IMAGE_SLOTS,
};

use super::*;

const MAX_TRACKED_BATCHES: usize = 64;
const NEAR_LIMIT_REMAINING_THRESHOLD: u32 = 3;
const IN_FLIGHT_ORDER_WAIT_LIMIT: Duration = Duration::from_secs(15);

/// Coordinates concurrent `fs.read` picture calls within one tool batch.
///
/// Disk reads and compression run without holding the lock. Registering each `fs.read` call's
/// batch ordinal at entry (before opening the file) and waiting for any earlier in-flight call
/// before slot admission keeps `img_N` handles and `image_pool` snapshots monotonic in call order.
/// Only confirmed picture calls apply their own `replace_images` declarations, preventing phantom
/// evictions from failed, text, or refused calls.
#[derive(Default)]
pub(crate) struct BatchImageCoordinator {
    state: Mutex<BatchImagePools>,
    order_changed: Condvar,
}

impl BatchImageCoordinator {
    pub(super) fn begin_in_flight(
        &self,
        batch_id: ToolBatchId,
        ordinal: u32,
    ) -> Result<InFlightGuard<'_>> {
        let mut pools =
            self.state.lock().map_err(|_| anyhow::anyhow!("fs.read.image_pool_lock_poisoned"))?;
        pools.in_flight.entry(batch_id).or_default().insert(ordinal);
        Ok(InFlightGuard { coordinator: self, batch_id, ordinal, active: true })
    }

    fn lock_in_call_order(
        &self,
        batch_id: ToolBatchId,
        ordinal: u32,
    ) -> Result<MutexGuard<'_, BatchImagePools>> {
        let mut pools =
            self.state.lock().map_err(|_| anyhow::anyhow!("fs.read.image_pool_lock_poisoned"))?;
        let deadline = Instant::now() + IN_FLIGHT_ORDER_WAIT_LIMIT;
        while pools
            .in_flight
            .get(&batch_id)
            .is_some_and(|set| set.range(..ordinal).next().is_some())
        {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (guard, timeout) = self
                .order_changed
                .wait_timeout(pools, remaining)
                .map_err(|_| anyhow::anyhow!("fs.read.image_pool_lock_poisoned"))?;
            pools = guard;
            if timeout.timed_out() {
                break;
            }
        }
        Ok(pools)
    }

    fn finish_in_flight(&self, pools: &mut BatchImagePools, batch_id: ToolBatchId, ordinal: u32) {
        if let Some(set) = pools.in_flight.get_mut(&batch_id) {
            set.remove(&ordinal);
            if set.is_empty() {
                pools.in_flight.remove(&batch_id);
            }
        }
        self.order_changed.notify_all();
    }
}

pub(super) struct InFlightGuard<'a> {
    coordinator: &'a BatchImageCoordinator,
    batch_id: ToolBatchId,
    ordinal: u32,
    active: bool,
}

impl InFlightGuard<'_> {
    fn complete(mut self, pools: &mut BatchImagePools) {
        self.active = false;
        self.coordinator.finish_in_flight(pools, self.batch_id, self.ordinal);
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(mut pools) = self.coordinator.state.lock() {
            self.coordinator.finish_in_flight(&mut pools, self.batch_id, self.ordinal);
        }
    }
}

/// Per-batch in-memory state for concurrent `fs.read` picture calls.
#[derive(Default)]
struct BatchImagePools {
    order: VecDeque<ToolBatchId>,
    entries: BTreeMap<ToolBatchId, FsReadImagePoolState>,
    in_flight: BTreeMap<ToolBatchId, BTreeSet<u32>>,
}

impl BatchImagePools {
    fn pool_mut(
        &mut self,
        batch_id: ToolBatchId,
        load_initial: impl FnOnce() -> Result<FsReadImagePoolState>,
    ) -> Result<&mut FsReadImagePoolState> {
        if !self.entries.contains_key(&batch_id) {
            let pool = load_initial()?;
            self.order.push_back(batch_id);
            self.entries.insert(batch_id, pool);
            while self.order.len() > MAX_TRACKED_BATCHES {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                }
            }
        }
        self.entries.get_mut(&batch_id).ok_or_else(|| anyhow::anyhow!("fs.read.image_pool_missing"))
    }
}

/// Registers an `fs.read` call before file I/O so parallel picture reads in the same wave commit
/// slots in call order while non-picture or failing reads release their slot immediately on drop.
pub(super) fn begin_fs_read<'a>(
    service: &'a AgentExecution,
    call: &CallContext,
) -> Result<InFlightGuard<'a>> {
    service.fs_image_batches.begin_in_flight(call.batch.tool_batch_id, call.validated.call.ordinal)
}

/// What a file's first bytes say it is, when it is a picture a model can be sent.
pub(in crate::agent_execution) fn picture_type(head: &[u8]) -> Option<&'static str> {
    aura_image_norm::detect_media_type(head)
}

pub(super) struct Picture {
    pub(super) path: String,
    pub(super) media_type: &'static str,
    pub(super) size: u64,
    /// Raw file bytes when within [`MAX_INPUT_IMAGE_BYTES`].
    pub(super) bytes: Option<Vec<u8>>,
    /// Active image slot selectors declared by this `fs.read` call.
    pub(super) replace_images: Vec<String>,
}

/// The picture the call reads, when its file is one; `None` for any other file.
pub(super) fn open(service: &AgentExecution, call: &CallContext) -> Result<Option<Picture>> {
    let content = &call.operation.content;
    let input: AgentFileReadInput = serde_json::from_value(content.action.clone())?;
    let replace_images = input.replace_images.clone();
    let (path, file) = if let Some(grant_id) = external_grant(call) {
        let relative = input.path.into_relative();
        let record = service.external_grants.record(grant_id)?;
        let resolved = service.external_grants.resolve_existing(
            grant_id,
            call.snapshot.session_id,
            &relative,
            aura_permission_domain::ExternalGrantCapability::Read,
            aura_windows_platform::NativeFileAccess::Read,
            content.identity.correlation_id,
        )?;
        (join_display(&record.selected_root.display, &relative), resolved.file)
    } else if policy_external_path(call).is_some() {
        let (path, file) =
            open_authorized_external(call, aura_windows_platform::NativeFileAccess::Read)?;
        (path.display, file)
    } else {
        let relative = input.path.into_relative();
        let resolved =
            service.workspace.resolver(call.snapshot.workspace_id)?.resolve_existing(&relative)?;
        if resolved.info.is_directory {
            return Ok(None);
        }
        let file = aura_windows_platform::open_verified_existing(
            &resolved.absolute_path,
            aura_windows_platform::NativeFileAccess::Read,
        )?;
        (relative.as_str().to_owned(), file)
    };
    if file.info().is_directory {
        return Ok(None);
    }
    let mut head = Vec::with_capacity(12);
    file.file().take(12).read_to_end(&mut head)?;
    let Some(media_type) = picture_type(&head) else { return Ok(None) };
    let size = file.file().metadata()?.len();
    let bytes = if size <= MAX_INPUT_IMAGE_BYTES {
        let mut bytes = head;
        file.file().take(MAX_INPUT_IMAGE_BYTES + 1 - bytes.len() as u64).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() as u64 == size, "agent.file_changed");
        Some(bytes)
    } else {
        None
    };
    Ok(Some(Picture { path, media_type, size, bytes, replace_images }))
}

struct PictureCallMeta {
    batch_id: ToolBatchId,
    call_ordinal: u32,
    owner: String,
    session_id: SessionId,
    agent_run_id: AgentRunId,
    model_step_id: ModelStepId,
}

/// The result of reading `picture`.
///
/// Compression runs before acquiring any store lock. Slot eviction, deduplication, and 16-slot
/// admission are coordinated atomically across parallel calls in the same tool batch.
pub(super) fn result(
    service: &AgentExecution,
    call: &CallContext,
    picture: Picture,
    in_flight: InFlightGuard<'_>,
) -> Result<Value> {
    let identity = &call.batch.invocation_identity;
    let meta = PictureCallMeta {
        batch_id: call.batch.tool_batch_id,
        call_ordinal: call.validated.call.ordinal,
        owner: call.operation.operation_id.to_string(),
        session_id: identity.session_id,
        agent_run_id: identity.agent_run_id,
        model_step_id: identity.model_step_id,
    };
    admit_picture(&service.fs_image_batches, meta, picture, in_flight, || {
        Ok(service.journal.lock()?)
    })
}

fn admit_picture<'s>(
    coordinator: &BatchImageCoordinator,
    meta: PictureCallMeta,
    picture: Picture,
    in_flight: InFlightGuard<'_>,
    lock_store: impl Fn() -> Result<MutexGuard<'s, V2Store>>,
) -> Result<Value> {
    let takes_images = step_takes_images(lock_store()?.database.connection(), meta.model_step_id)?;
    if !takes_images {
        drop(in_flight);
        return Ok(serde_json::to_value(AgentFilePictureResult {
            path: picture.path,
            media_type: picture.media_type.to_owned(),
            byte_length: picture.size,
            sent_byte_length: None,
            dimensions: None,
            shown_to_model: false,
            image_artifact_id: None,
            image_slot_id: None,
            replaced_artifact_ids: Vec::new(),
            image_pool: None,
            note: "这是一张图片。当前模型不接收图片，看不到它的内容；需要时请用户描述。".to_owned(),
        })?);
    }

    let normalized = match picture.bytes.as_deref() {
        Some(raw) => aura_image_norm::normalize_for_model(raw),
        None => Err(ImageNormError::TooLarge {
            byte_length: picture.size,
            limit: MAX_INPUT_IMAGE_BYTES,
        }),
    };

    let mut pools = coordinator.lock_in_call_order(meta.batch_id, meta.call_ordinal)?;
    let pool = pools.pool_mut(meta.batch_id, || {
        let store = lock_store()?;
        Ok(step_fs_read_image_pool(store.database.connection(), meta.model_step_id)?)
    })?;
    let (replaced_artifact_ids, unmatched) = pool.evict(&picture.replace_images);

    let norm = match normalized {
        Ok(norm) => norm,
        Err(err) => {
            let status = pool.status();
            let note = normalization_error_note(&err, &unmatched, &status);
            in_flight.complete(&mut pools);
            return Ok(serde_json::to_value(AgentFilePictureResult {
                path: picture.path,
                media_type: picture.media_type.to_owned(),
                byte_length: picture.size,
                sent_byte_length: None,
                dimensions: None,
                shown_to_model: false,
                image_artifact_id: None,
                image_slot_id: None,
                replaced_artifact_ids,
                image_pool: Some(status),
                note,
            })?);
        }
    };

    let content_hash = ContentHash::sha256(&norm.bytes);
    if let Some(existing) = pool.find_by_content_hash(&content_hash) {
        let existing_slot = existing.slot_id.clone();
        let status = pool.status();
        let note = duplicate_note(&existing_slot, &unmatched, &status);
        in_flight.complete(&mut pools);
        return Ok(serde_json::to_value(AgentFilePictureResult {
            path: picture.path,
            media_type: norm.media_type.to_owned(),
            byte_length: picture.size,
            sent_byte_length: Some(norm.bytes.len() as u64),
            dimensions: Some(norm.sent_dimensions),
            shown_to_model: false,
            image_artifact_id: None,
            image_slot_id: Some(existing_slot),
            replaced_artifact_ids,
            image_pool: Some(status),
            note,
        })?);
    }

    if pool.slots.len() >= MAX_FS_READ_IMAGE_SLOTS as usize {
        let status = pool.status();
        let note = full_pool_note(&unmatched, &status);
        in_flight.complete(&mut pools);
        return Ok(serde_json::to_value(AgentFilePictureResult {
            path: picture.path,
            media_type: norm.media_type.to_owned(),
            byte_length: picture.size,
            sent_byte_length: None,
            dimensions: Some(norm.sent_dimensions),
            shown_to_model: false,
            image_artifact_id: None,
            image_slot_id: None,
            replaced_artifact_ids,
            image_pool: Some(status),
            note,
        })?);
    }

    let id = ArtifactId::new();
    let owner = &meta.owner;
    lock_store()?.database.unit_of_work(|tx| {
        let at = UtcTimestamp::now();
        aura_persistence_core::artifact::put(tx, id, owner, norm.media_type, &norm.bytes, at)?;
        for reader in [meta.session_id.to_string(), meta.agent_run_id.to_string()] {
            aura_persistence_core::artifact::grant_access(tx, id, owner, &reader)?;
        }
        Ok::<(), aura_persistence_core::PersistenceCoreError>(())
    })?;

    let slot_id = pool.allocate_slot_id();
    let sent_len = norm.bytes.len() as u64;
    let [w, h] = norm.sent_dimensions;
    pool.slots.push(FsReadImageSlot {
        slot_id: slot_id.clone(),
        source_event_id: EventId::new(),
        artifact_id: id,
        path: picture.path.clone(),
        dim: format!("{w}x{h}"),
        kb: u32::try_from(sent_len.div_ceil(1024)).unwrap_or(u32::MAX),
        byte_length: sent_len,
        content_hash: Some(content_hash),
    });
    let status = pool.status();
    let note = attached_note(&slot_id, &norm, &unmatched, &status);
    in_flight.complete(&mut pools);

    Ok(serde_json::to_value(AgentFilePictureResult {
        path: picture.path,
        media_type: norm.media_type.to_owned(),
        byte_length: picture.size,
        sent_byte_length: Some(sent_len),
        dimensions: Some(norm.sent_dimensions),
        shown_to_model: true,
        image_artifact_id: Some(id),
        image_slot_id: Some(slot_id),
        replaced_artifact_ids,
        image_pool: Some(status),
        note,
    })?)
}

fn attached_note(
    slot_id: &str,
    norm: &NormalizedImage,
    unmatched: &[String],
    status: &AgentImagePoolStatus,
) -> String {
    let mut parts = Vec::new();
    let prefix = if norm.animated_first_frame_only {
        format!(
            "动图首帧已压缩附带（{slot_id}，池 {}/{}，剩余 {} 槽）。",
            status.used, status.limit, status.remaining
        )
    } else if norm.compressed {
        format!(
            "图片已压缩附带（{slot_id}，池 {}/{}，剩余 {} 槽）。",
            status.used, status.limit, status.remaining
        )
    } else {
        format!(
            "图片已附带（{slot_id}，池 {}/{}，剩余 {} 槽）。",
            status.used, status.limit, status.remaining
        )
    };
    parts.push(prefix);
    if status.remaining <= NEAR_LIMIT_REMAINING_THRESHOLD {
        parts.push(
            "槽位将满；需继续读图时建议一次用 replace_images 批量清理过时图片（支持 [\"all\"]）以减少缓存重建。"
                .to_owned(),
        );
    } else {
        parts.push("上下文压缩前持续占位，请按需读取。".to_owned());
    }
    append_unmatched(&mut parts, unmatched);
    parts.join("")
}

fn duplicate_note(slot_id: &str, unmatched: &[String], status: &AgentImagePoolStatus) -> String {
    let mut parts = vec![format!(
        "该图片已在图片池中（{slot_id}，内容未变，未重复占位；池 {}/{}，剩余 {} 槽）。",
        status.used, status.limit, status.remaining
    )];
    append_unmatched(&mut parts, unmatched);
    parts.join("")
}

fn full_pool_note(unmatched: &[String], status: &AgentImagePoolStatus) -> String {
    let mut parts = vec![format!(
        "图片池已满（{}/{}，剩余 0 槽），未附带此图。请用 replace_images 一次批量清理 image_pool 中的过时 id（或 [\"all\"]）后重读。",
        status.used, status.limit
    )];
    append_unmatched(&mut parts, unmatched);
    parts.join("")
}

fn normalization_error_note(
    err: &ImageNormError,
    unmatched: &[String],
    status: &AgentImagePoolStatus,
) -> String {
    let reason = match err {
        ImageNormError::TooLarge { .. } => "图片超过 20 MB 或压缩后仍超限，没有发给你。",
        ImageNormError::UnsupportedFormat | ImageNormError::DecodeFailed => {
            "图片解码失败或格式损坏，没有发给你。"
        }
        ImageNormError::EncodeFailed => "图片压缩失败，没有发给你。",
    };
    let mut parts = vec![format!(
        "{reason}（池 {}/{}，剩余 {} 槽）",
        status.used, status.limit, status.remaining
    )];
    append_unmatched(&mut parts, unmatched);
    parts.join("")
}

fn append_unmatched(parts: &mut Vec<String>, unmatched: &[String]) {
    if !unmatched.is_empty() {
        parts.push(format!("未匹配的 replace_images：{}。", unmatched.join(", ")));
    }
}

#[cfg(test)]
#[path = "picture_tests.rs"]
mod tests;
