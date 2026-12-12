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
    positions: BTreeMap<(EventId, ArtifactId), usize>,
}

impl MediaPrefix {
    fn new(snapshot: &ContextProjectionSnapshot) -> Self {
        Self {
            positions: snapshot
                .attachments
                .iter()
                .enumerate()
                .map(|(index, a)| ((a.source_event_id, a.artifact_id), index))
                .collect(),
        }
    }
}

fn project_images(images: Vec<Image>, preceding: Option<&MediaPrefix>) -> (Vec<Image>, Vec<Image>) {
    let count = images.iter().filter(|image| image.picture.uses_slot()).count();
    let mut to_omit = count - carried(count);
    let (mut selected, omitted): (Vec<_>, _) = images.into_iter().partition(|image| {
        if let Picture::Frames { latest, .. } = &image.picture {
            return *latest;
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
        let session = turn.session_id;
        let root_message = turn.root_user_event_id;
        let turn_id = turn.turn_task_id;
        let current = current.to_vec();
        let journal = Arc::clone(&self.execution.journal);
        self.store
            .run_critical(
                StoreStep::run(turn.agent_run_id, "agent.context.screenshots"),
                StoreAccess::Read,
                move || {
                    let journal = journal.lock()?;
                    let db = journal.database.connection();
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
                    let (selected, omitted) = project_images(candidates, previous.as_ref());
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
