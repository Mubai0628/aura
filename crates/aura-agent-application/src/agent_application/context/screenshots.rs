//! Resolve the pictures still carried by a request. Select from metadata before reading bytes.
#[path = "screenshots/images.rs"]
mod images;

use self::images::{Image, Picture, tool_pictures};
use super::*;
use aura_model_domain::{ModelAttachmentSnapshot, ResolvedModelAttachment};
use std::collections::{BTreeMap, BTreeSet};

pub use images::media_result;

const SENT: usize = 8;
const BATCH: usize = 3;
const SCREENSHOT_POOL_HIGH_BYTES: u64 = 1_536 * 1024;
const SCREENSHOT_POOL_LOW_BYTES: u64 = 768 * 1024;
const SCREENSHOT_POOL_MIN_KEEP: usize = 2;

fn carried(count: usize) -> usize {
    if count <= SENT { count } else { SENT + (count - SENT) % BATCH }
}

struct Shot {
    image: Image,
    attachment: ResolvedModelAttachment,
}

#[derive(Default)]
pub struct Screenshots {
    shots: Vec<Shot>,
    omitted: Vec<Image>,
    unsupported: BTreeSet<EventId>,
    unread: Vec<(EventId, String)>,
}

#[derive(Default)]
pub struct ImageProjection {
    pub unread: Vec<String>,
    pub notices: BTreeMap<EventId, Vec<String>>,
}

struct MediaPrefix {
    events: BTreeSet<EventId>,
    positions: BTreeMap<(EventId, ArtifactId), usize>,
}

impl MediaPrefix {
    fn new(snapshot: &ContextProjectionSnapshot) -> Self {
        Self {
            events: snapshot
                .conversation_items
                .iter()
                .map(LogicalConversationItem::source_event_id)
                .collect(),
            positions: snapshot
                .attachments
                .iter()
                .enumerate()
                .map(|(index, a)| ((a.source_event_id, a.artifact_id), index))
                .collect(),
        }
    }

    fn admits(&self, event: EventId, artifact: ArtifactId) -> bool {
        !self.events.contains(&event) || self.positions.contains_key(&(event, artifact))
    }
}

fn active_fs_read_images(
    items: &[LogicalConversationItem],
    current: &[EventId],
    preceding: Option<&MediaPrefix>,
) -> BTreeSet<(EventId, ArtifactId)> {
    // Active `fs.read` pictures use an independent 16-slot pool with explicit batch eviction,
    // separate from the sliding screenshot window. Entries already omitted from an adopted prefix
    // (such as budget-deferred pictures) are excluded before enforcing the 16-slot ceiling.
    let extra_user_turns = usize::from(current.iter().any(|id| {
        !items.iter().any(|item| {
            matches!(
                item,
                LogicalConversationItem::User { source_event_id, .. } if source_event_id == id
            )
        })
    }));
    let pool = match preceding {
        Some(prefix) => aura_persistence_v2::model::images::project_fs_read_pool_for_turn(
            items,
            extra_user_turns,
            |event, artifact| prefix.admits(event, artifact),
        ),
        None => aura_persistence_v2::model::images::project_fs_read_pool_for_turn(
            items,
            extra_user_turns,
            |_, _| true,
        ),
    };
    pool.slots.into_iter().map(|slot| (slot.source_event_id, slot.artifact_id)).collect()
}

fn project_images(
    images: Vec<Image>,
    active_fs_read: &BTreeSet<(EventId, ArtifactId)>,
    preceding: Option<&MediaPrefix>,
) -> (Vec<Image>, Vec<Image>) {
    let count = images.iter().filter(|image| image.picture.uses_slot()).count();
    let mut to_omit = count - carried(count);
    let (mut selected, omitted): (Vec<_>, _) = images.into_iter().partition(|image| {
        if let Picture::Frames { latest, .. } = &image.picture {
            return *latest;
        }
        if image.picture.is_file() {
            return active_fs_read.contains(&(image.event, image.artifact));
        }
        if image.picture.uses_slot() && to_omit > 0 {
            to_omit -= 1;
            return false;
        }
        true
    });
    // Preserve the order of the part that was already admitted, including frames within a group.
    // The prefix is free to lose a complete quota batch and append new pictures.
    if let Some(prefix) = preceding {
        selected.sort_by_key(|image| {
            prefix.positions.get(&(image.event, image.artifact)).copied().unwrap_or(usize::MAX)
        });
    }
    (selected, omitted)
}

fn enforce_slot_byte_budget(shots: &mut Vec<Shot>, omitted: &mut Vec<Image>) {
    let mut slot_count = shots.iter().filter(|shot| shot.image.picture.uses_slot()).count();
    let mut slot_bytes: u64 = shots
        .iter()
        .filter(|shot| shot.image.picture.uses_slot())
        .fold(0_u64, |acc, shot| acc.saturating_add(shot.attachment.snapshot.byte_length));
    if slot_bytes <= SCREENSHOT_POOL_HIGH_BYTES || slot_count <= SCREENSHOT_POOL_MIN_KEEP {
        return;
    }
    while slot_bytes > SCREENSHOT_POOL_LOW_BYTES && slot_count > SCREENSHOT_POOL_MIN_KEEP {
        let Some(index) = shots.iter().position(|shot| shot.image.picture.uses_slot()) else {
            break;
        };
        let removed = shots.remove(index);
        slot_bytes = slot_bytes.saturating_sub(removed.attachment.snapshot.byte_length);
        slot_count = slot_count.saturating_sub(1);
        omitted.push(removed.image);
    }
}

enum Slot {
    User(EventId),
    Tool(Vec<Image>),
}

fn slots(items: &[LogicalConversationItem], current: &[EventId]) -> Vec<Slot> {
    let mut tools = tool_pictures(items);
    items
        .iter()
        .filter_map(|item| match item {
            LogicalConversationItem::User { source_event_id, .. } => {
                Some(Slot::User(*source_event_id))
            }
            LogicalConversationItem::ToolResult { source_event_id, .. } => {
                tools.remove(source_event_id).map(Slot::Tool)
            }
            _ => None,
        })
        .chain(current.iter().copied().map(Slot::User))
        .collect()
}

impl AgentApplication {
    pub async fn screenshots(
        self: &Arc<Self>,
        turn: &TurnTask,
        items: &[LogicalConversationItem],
        current: &[EventId],
        takes_images: bool,
        previous: Option<&ContextProjectionSnapshot>,
    ) -> anyhow::Result<Screenshots> {
        let slots = slots(items, if takes_images { current } else { &[] });
        if slots.is_empty() {
            return Ok(Screenshots::default());
        }
        let previous = previous.map(MediaPrefix::new);
        let active_fs_read = if takes_images {
            active_fs_read_images(items, current, previous.as_ref())
        } else {
            BTreeSet::new()
        };
        let session = turn.session_id;
        let root_message = turn.root_user_event_id;
        let turn_id = turn.turn_task_id;
        let current = current.to_vec();
        self.store
            .read_snapshot(
                StoreStep::run(turn.agent_run_id, "agent.context.screenshots"),
                move |db| {
                    if !takes_images {
                        // The original message or receipt can say its images were visible.
                        // Resolve only metadata, with one correction per historical event.
                        let unsupported = candidates(db, slots, &BTreeSet::new())?
                            .into_iter()
                            .map(|image| image.event)
                            .collect();
                        return Ok(Screenshots { unsupported, ..Screenshots::default() });
                    }
                    let mut own = BTreeSet::from([root_message]);
                    own.extend(current);
                    own.extend(
                        inbox::consumed(db, turn_id)?
                            .into_iter()
                            .flat_map(|group| group.user_event_ids),
                    );
                    let candidates = candidates(db, slots, &own)?;
                    let (selected, omitted) =
                        project_images(candidates, &active_fs_read, previous.as_ref());
                    let mut screenshots = Screenshots { omitted, ..Screenshots::default() };
                    let owner = session.to_string();
                    for image in selected {
                        let loaded =
                            artifact::read(db, image.artifact, &owner).ok().and_then(|bytes| {
                                let media_type =
                                    crate::agent_application::browser_screenshot::image_media_type(
                                        &bytes,
                                    )?;
                                Some(ResolvedModelAttachment {
                                    snapshot: ModelAttachmentSnapshot {
                                        source_event_id: image.event,
                                        artifact_id: image.artifact,
                                        file_reference_id: None,
                                        display_name: image.name.clone(),
                                        media_type: media_type.into(),
                                        byte_length: bytes.len() as u64,
                                        content_hash: ContentHash::sha256(&bytes),
                                    },
                                    bytes: bytes.into(),
                                })
                            });
                        if let Some(attachment) = loaded {
                            screenshots.shots.push(Shot { image, attachment });
                        } else if image.picture.is_user() {
                            screenshots.unread.push((image.event, image.name));
                        }
                    }
                    enforce_slot_byte_budget(&mut screenshots.shots, &mut screenshots.omitted);
                    Ok(screenshots)
                },
            )
            .await
    }
}

fn candidates(
    db: &aura_persistence_core::Connection,
    slots: Vec<Slot>,
    protected: &BTreeSet<EventId>,
) -> anyhow::Result<Vec<Image>> {
    let mut images = Vec::new();
    let mut seen = BTreeSet::new();
    for slot in slots {
        let message = match slot {
            Slot::Tool(results) => {
                images.extend(results);
                continue;
            }
            Slot::User(message) if seen.insert(message) => message,
            Slot::User(_) => continue,
        };
        let Some((_, attachments)) =
            aura_persistence_v2::agent::attachments::of_message(db, message)?
        else {
            continue;
        };
        images.extend(attachments.into_iter().filter_map(|value| {
            let AgentMessageAttachment::Image { name, artifact_id, .. } = value else {
                return None;
            };
            Some(Image {
                event: message,
                artifact: artifact_id,
                name,
                picture: Picture::User { current: protected.contains(&message) },
            })
        }));
    }
    Ok(images)
}

impl Screenshots {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shots.is_empty()
    }

    /// Use the same selection through retries, applying it only where the source remains visible.
    /// `deferred` are the images this preparation had to leave out to fit the window.
    pub fn attach(
        &self,
        input: &mut ContextPreparationInput,
        deferred: &BTreeSet<ArtifactId>,
    ) -> ImageProjection {
        let events: BTreeSet<_> = input
            .recent_history_items
            .iter()
            .map(LogicalConversationItem::source_event_id)
            .chain(current_messages(&input.trigger))
            .collect();
        let tool_items: BTreeMap<_, _> = input
            .recent_history_items
            .iter()
            .filter_map(|item| match item {
                LogicalConversationItem::ToolResult { source_event_id, .. } => {
                    Some((*source_event_id, item))
                }
                _ => None,
            })
            .collect();
        let kept = self.shots.iter().filter(|shot| {
            if deferred.contains(&shot.image.artifact) {
                false
            } else if shot.image.picture.is_user() {
                events.contains(&shot.image.event)
            } else {
                tool_items.get(&shot.image.event).is_some_and(|item| shot.image.still_shown(item))
            }
        });
        input.attachments = kept.clone().map(|shot| shot.attachment.snapshot.clone()).collect();
        input.attachment_egress_sources = kept
            .map(|shot| {
                let attachment = &shot.attachment.snapshot;
                let (source_kind, data_class, authorization_basis) = if shot.image.picture.is_user()
                {
                    (
                        ModelEgressSourceKind::UserEvent,
                        NetworkDataClass::UserFileContent,
                        ModelEgressAuthorizationBasis::UserSubmission,
                    )
                } else {
                    (
                        ModelEgressSourceKind::ToolResult,
                        NetworkDataClass::WorkspaceSource,
                        ModelEgressAuthorizationBasis::ModelChannelPolicy,
                    )
                };
                ModelEgressSourceDraft {
                    source_ref: ContextSourceRef::Artifact { artifact_id: attachment.artifact_id },
                    source_kind,
                    data_class,
                    content_hash: attachment.content_hash.clone(),
                    byte_length: attachment.byte_length,
                    authorization_basis,
                }
            })
            .collect();
        let mut notices = BTreeMap::<_, Vec<_>>::new();
        for &event in self.unsupported.intersection(&events) {
            notices.entry(event).or_default().push(
                "[This model cannot receive images. Earlier visibility refers to the original request. No image or video frame pixels were delivered here.]".to_owned(),
            );
        }
        for image in self.omitted.iter().filter(|image| events.contains(&image.event)) {
            notices.entry(image.event).or_default().push(image.notice());
        }
        for image in self
            .shots
            .iter()
            .map(|shot| &shot.image)
            .filter(|image| deferred.contains(&image.artifact) && events.contains(&image.event))
        {
            notices.entry(image.event).or_default().push(image.deferred_notice());
        }
        let unread = self
            .unread
            .iter()
            .filter(|(event, _)| events.contains(event))
            .map(|(_, name)| name.clone())
            .collect();
        ImageProjection { unread, notices }
    }

    pub fn resolved(
        &self,
        attachments: &[ModelAttachmentSnapshot],
    ) -> anyhow::Result<Vec<ResolvedModelAttachment>> {
        attachments
            .iter()
            .map(|snapshot| {
                self.shots
                    .iter()
                    .find(|shot| shot.attachment.snapshot == *snapshot)
                    .map(|shot| shot.attachment.clone())
                    .ok_or_else(|| anyhow::anyhow!("context.attachment_unresolved"))
            })
            .collect()
    }
}

/// The user messages a step itself sends, after the history.
pub(in crate::agent_application::context) fn current_messages(
    trigger: &ContextPreparationTriggerV1,
) -> Vec<EventId> {
    match trigger {
        ContextPreparationTriggerV1::UserSubmission { user_event_id } => vec![*user_event_id],
        ContextPreparationTriggerV1::UserBatch { user_event_ids } => user_event_ids.clone(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "screenshots_tests.rs"]
mod tests;
