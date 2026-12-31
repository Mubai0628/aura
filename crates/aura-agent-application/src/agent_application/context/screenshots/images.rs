//! Metadata and re-opening instructions for images authorized as part of a conversation.
use super::*;
use aura_agent_domain::{MAX_MEDIA_FRAMES, MediaFramesResult};
use aura_tool_contract::{ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1};
use serde_json::Value;
use std::path::Path;

pub(super) enum Picture {
    File { path: Option<String> },
    Screenshot { capture: &'static str },
    Frames { latest: bool, path: Option<String> },
    User { current: bool },
}

impl Picture {
    pub(super) fn uses_slot(&self) -> bool {
        matches!(self, Self::Screenshot { .. } | Self::User { current: false })
    }

    pub(super) fn is_file(&self) -> bool {
        matches!(self, Self::File { .. })
    }

    pub(super) fn is_user(&self) -> bool {
        matches!(self, Self::User { .. })
    }
}

pub(super) struct Image {
    pub event: EventId,
    pub artifact: ArtifactId,
    pub name: String,
    pub picture: Picture,
}

impl Image {
    pub(super) fn still_shown(&self, item: &LogicalConversationItem) -> bool {
        let LogicalConversationItem::ToolResult { tool_name, content, is_error: false, .. } = item
        else {
            return false;
        };
        if matches!(self.picture, Picture::Frames { .. }) {
            return tool_name == "media.frames"
                && media_result(content).is_some_and(|result| {
                    result.shown_to_model
                        && result.sheet_artifact_id.map_or_else(
                            || {
                                result
                                    .frames
                                    .iter()
                                    .take(MAX_MEDIA_FRAMES)
                                    .any(|frame| frame.image_artifact_id == Some(self.artifact))
                            },
                            |sheet| sheet == self.artifact,
                        )
                });
        }
        picture(self.event, tool_name, content).is_some_and(|image| image.artifact == self.artifact)
    }

    pub(super) fn notice(&self) -> String {
        let path = match &self.picture {
            Picture::File { path } | Picture::Frames { path, .. } => path.as_deref(),
            _ => None,
        };
        let path = path.map_or_else(
            || "No original file path.".to_owned(),
            |path| format!("Original path {path:?}."),
        );
        let recover = match &self.picture {
            Picture::File { path: Some(path) } => {
                format!("Use fs.read with path {path:?} and range_kind full to view it.")
            }
            Picture::File { path: None } => {
                "Use fs.read again with the path from the original call.".into()
            }
            Picture::Screenshot { capture } => {
                format!("Use {capture} to capture the same surface again.")
            }
            Picture::Frames { .. } => {
                "Use media.frames again with the original path and frame selection.".into()
            }
            Picture::User { .. } => {
                "Ask the user to attach this image again if you need to see it.".into()
            }
        };
        format!(
            "[Image omitted from this request. Name {:?}, artifact ID {}. {path} {recover}]",
            self.name, self.artifact
        )
    }

    /// Opening the same image again would not fit either, so this names no way to reopen it.
    pub(super) fn deferred_notice(&self) -> String {
        format!(
            "[Image left out of this request because it did not fit in the context window. Name \
             {:?}, artifact ID {}. It remains in the session; its pixels were not delivered. \
             Continue other work, and ask for a specific crop or page only if its contents are \
             needed.]",
            self.name, self.artifact
        )
    }
}

fn shown_screenshot(value: &Value) -> Option<ArtifactId> {
    match value {
        Value::Object(fields) => {
            if fields.get("shown_to_model") == Some(&Value::Bool(true))
                && let Some(id) = fields.get("image_artifact_id").and_then(Value::as_str)
            {
                return id.parse().ok();
            }
            fields.values().find_map(shown_screenshot)
        }
        Value::Array(values) => values.iter().find_map(shown_screenshot),
        _ => None,
    }
}

fn projected_json(content: &str) -> Option<Value> {
    // A previously adopted view can carry Core's image notice after the structured result.
    serde_json::Deserializer::from_str(content).into_iter().next()?.ok()
}

/// Only the typed successful payload at the result's position is authoritative.
pub fn media_result(content: &str) -> Option<MediaFramesResult> {
    let mut view = projected_json(content)?;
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

fn media_group(event: EventId, content: &str, latest: bool, path: Option<&str>) -> Vec<Image> {
    let Some(result) = media_result(content).filter(|result| result.shown_to_model) else {
        return vec![];
    };
    let image = |artifact, name| Image {
        event,
        artifact,
        name,
        picture: Picture::Frames { latest, path: path.map(str::to_owned) },
    };
    if let Some(artifact) = result.sheet_artifact_id {
        vec![image(artifact, "video contact sheet".to_owned())]
    } else {
        result
            .frames
            .into_iter()
            .take(MAX_MEDIA_FRAMES)
            .filter_map(|frame| {
                frame.image_artifact_id.map(|artifact| {
                    image(artifact, format!("video frame at {:.3}s", frame.actual_time))
                })
            })
            .collect()
    }
}

fn picture(event: EventId, tool: &str, content: &str) -> Option<Image> {
    let (name, capture) = match tool {
        "browser.screenshot" => ("browser screenshot", "browser.screenshot"),
        "chrome.screenshot" => ("Chrome screenshot", "chrome.screenshot"),
        "computer.screenshot" | "computer.act" | "computer.input" => {
            ("desktop screenshot", "computer.screenshot")
        }
        "fs.read" => ("picture file", "fs.read"),
        _ => return None,
    };
    let value = projected_json(content)?;
    let artifact = shown_screenshot(&value)?;
    let (name, picture) = if tool == "fs.read" {
        let path = value
            .pointer("/outcome/payload/value/path")
            .and_then(Value::as_str)
            .or_else(|| value.get("path").and_then(Value::as_str));
        let name = path
            .and_then(|path| Path::new(path).file_name())
            .and_then(|name| name.to_str())
            .unwrap_or(name);
        (name.to_owned(), Picture::File { path: path.map(str::to_owned) })
    } else {
        (name.to_owned(), Picture::Screenshot { capture })
    };
    Some(Image { event, artifact, name, picture })
}

pub(super) fn tool_pictures(items: &[LogicalConversationItem]) -> BTreeMap<EventId, Vec<Image>> {
    let video_paths: BTreeMap<_, _> = items
        .iter()
        .filter_map(|item| match item {
            LogicalConversationItem::Assistant { tool_calls, .. } => Some(tool_calls),
            _ => None,
        })
        .flatten()
        .filter(|call| call.canonical_name == "media.frames")
        .filter_map(|call| {
            let input: Value = serde_json::from_str(&call.arguments_json).ok()?;
            Some((call.tool_call_id, input["path"].as_str()?.to_owned()))
        })
        .collect();
    let mut newest_media = true;
    let mut pictures = BTreeMap::new();
    for item in items.iter().rev() {
        let LogicalConversationItem::ToolResult {
            source_event_id,
            tool_call_id,
            tool_name,
            content,
            is_error,
            ..
        } = item
        else {
            continue;
        };
        let event = *source_event_id;
        if tool_name == "media.frames" {
            if !*is_error {
                let path = video_paths.get(tool_call_id).map(String::as_str);
                let group = media_group(event, content, newest_media, path);
                if !group.is_empty() {
                    pictures.insert(event, group);
                }
            }
            newest_media = false;
        } else if !*is_error && let Some(image) = picture(event, tool_name, content) {
            pictures.insert(event, vec![image]);
        }
    }
    pictures
}
