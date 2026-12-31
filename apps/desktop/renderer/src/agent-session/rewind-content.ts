import type {
  AgentAttachmentDraft,
  AgentMessageReference,
  AgentUserMessageView,
} from '@aura/contracts/generated';
import { cachedBody, pageCacheKey, queueId } from './message-text-cache';
import { readWholeText } from './whole-text';

export function availableText(session: string, message: AgentUserMessageView) {
  if (new TextEncoder().encode(message.text).length === message.total_bytes) return message.text;
  if (!message.sealed_revision) return undefined;
  const id = queueId(session, { kind: 'user', event_id: message.event_id });
  return cachedBody(
    pageCacheKey(id, message.sealed_revision, message.total_bytes),
    message.text,
    message.total_bytes,
  );
}

export async function originalText(session: string, message: AgentUserMessageView) {
  const encoder = new TextEncoder();
  const text = await readWholeText(
    session,
    { kind: 'user', event_id: message.event_id },
    message.total_bytes,
  );
  if (encoder.encode(text).length !== message.total_bytes || !text.startsWith(message.text)) {
    throw Error('rewind.incomplete');
  }
  return text;
}

type FilePart = NonNullable<AgentUserMessageView['attachments']>[number];
type Part =
  | { kind: 'attachment'; label: string; file: FilePart }
  | { kind: 'path'; label: string }
  | { kind: 'skill'; label: string; id: string }
  | { kind: 'unavailable'; label: string };

// Display labels of other sessions are not their identities. A new session
// cannot inherit an external grant from an earlier one.
export function messageParts(message: AgentUserMessageView) {
  const parts: Part[] = [];
  for (const file of message.attachments ?? []) {
    if (file.kind === 'file') parts.push({ kind: 'path', label: file.path });
    else if (file.kind === 'external_file') parts.push({ kind: 'unavailable', label: file.name });
    else parts.push({ kind: 'attachment', label: file.name, file });
  }
  for (const ref of message.references ?? []) {
    parts.push({ kind: ref.kind === 'session' ? 'unavailable' : 'path', label: ref.label });
  }
  for (const skill of message.skills ?? [])
    parts.push({ kind: 'skill', label: skill.name, id: skill.skill_id });
  return parts;
}

async function replayableAttachment(
  session_id: string,
  file: FilePart,
): Promise<AgentAttachmentDraft> {
  if (file.kind === 'text') {
    const result = await window.aura.v1.readAttachmentText({
      session_id,
      artifact_id: file.artifact_id,
    });
    if (result.ok && new TextEncoder().encode(result.value.text).length === file.byte_length) {
      return { kind: 'text', name: file.name, text: result.value.text };
    }
  } else if (file.kind === 'image') {
    const result = await window.aura.v1.browser?.readScreenshot({
      session_id,
      artifact_id: file.artifact_id,
    });
    if (result?.ok && result.value.media_type === file.media_type) {
      return {
        kind: 'image',
        name: file.name,
        media_type: file.media_type,
        data_base64: result.value.data_base64,
      };
    }
  }
  throw new Error('rewind.attachment');
}

export async function rewindContent(sessionId: string, parts: readonly Part[]) {
  const references: AgentMessageReference[] = [];
  const skillIds: string[] = [];
  const files: FilePart[] = [];
  for (const part of parts) {
    switch (part.kind) {
      case 'attachment':
        files.push(part.file);
        break;
      case 'path':
        references.push({ kind: 'workspace_path', path: part.label });
        break;
      case 'skill':
        skillIds.push(part.id);
        break;
      case 'unavailable':
        throw Error('rewind.reselect');
    }
  }
  const attachments = await Promise.all(files.map((file) => replayableAttachment(sessionId, file)));
  return {
    ...(references.length && { references }),
    ...(skillIds.length && { skill_ids: skillIds }),
    ...(attachments.length && { attachments }),
  };
}
