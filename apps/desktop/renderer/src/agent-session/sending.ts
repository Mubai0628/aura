import { useSyncExternalStore } from 'react';
import type {
  AgentInboxProjection,
  AgentSessionProjection,
  MessageReferenceView,
} from '@aura/contracts/generated';
import type { SendingAttachmentPreview } from '../composer-attachments/attachment-files';
import type { MessageFlight } from './message-flight';

/** A message on its way to Core, shown in its conversation from the moment it is sent. */
export interface Sending {
  text: string;
  /** Names of the pictures and files sent with it. */
  files: string[];
  /** Rich previews for thumbnails and file cards rendered during sending and flight. */
  attachments?: readonly SendingAttachmentPreview[] | undefined;
  /** Session references rendered during sending and flight so height matches the landed bubble. */
  references?: readonly MessageReferenceView[] | undefined;
  /** Chosen Skills rendered during sending and flight so height matches the landed bubble. */
  skills?: ReadonlyArray<{ name: string }> | undefined;
  /** Core accepted it; it goes once the conversation shows it. */
  accepted: boolean;
  /** The last turn before this send, so identical repeated text does not match the previous turn. */
  afterTurnId?: string | undefined;
  /** Composer origin captured for the send arc transition animation. */
  flight?: MessageFlight | undefined;
}

/** How long an accepted message waits to appear before it stops being shown here. */
const SHOWN_FOR_MS = 15_000;

const pending = new Map<string, Sending>();
export const hasUnconfirmedSending = () => [...pending.values()].some((item) => !item.accepted);
const listeners = new Set<() => void>();
const changed = () => listeners.forEach((listener) => listener());

/** Shows `sending` in the conversation `key` names: a local draft's ID or a session's. */
export function startSending(key: string, sending: Omit<Sending, 'accepted'>): void {
  pending.set(key, { ...sending, accepted: false });
  changed();
}

export function endSending(key: string): void {
  if (pending.delete(key)) changed();
}

/** Core accepted the message; it keeps showing until the conversation has it. */
export function acceptSending(key: string): void {
  const sending = pending.get(key);
  if (!sending) return;
  const accepted = { ...sending, accepted: true };
  pending.set(key, accepted);
  changed();
  setTimeout(() => {
    if (pending.get(key) === accepted) endSending(key);
  }, SHOWN_FOR_MS);
}

export function useSending(key: string | undefined): Sending | undefined {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => (key ? pending.get(key) : undefined),
  );
}

const normalized = (text: string) => text.replace(/\s+/gu, ' ').trim();

function matchesSendingText(preview: string, sendingText: string): boolean {
  const text = normalized(sendingText);
  const shown = normalized(preview);
  return shown === text || (shown.length > 0 && text.startsWith(shown));
}

/**
 * True when an idle session's inbox temporarily holds the message being submitted before Core's
 * drain transaction moves it into the new turn. Paused queues and pause errors always surface.
 */
export function isTransientIdleInbox(
  inbox: AgentInboxProjection | undefined,
  activeTurn: string | undefined,
  sending: Sending | undefined,
): boolean {
  if (!sending || activeTurn || !inbox) return false;
  if (inbox.paused || inbox.pause_reason) return false;
  const queued = inbox.messages.filter((message) => message.destination.lane !== 'addition');
  if (queued.length === 0) return false;
  return (
    (!sending.accepted && queued.length === 1) ||
    queued.every((message) => matchesSendingText(message.text, sending.text))
  );
}

/** Whether the conversation already shows the message: a newer turn or a queued message has it. */
export function shownIn(projection: AgentSessionProjection | undefined, sending: Sending): boolean {
  if (!projection) return false;
  const latest = projection.turns.at(-1);
  const isNewTurn =
    sending.afterTurnId === undefined || latest?.turn.turn_task_id !== sending.afterTurnId;
  if (
    isNewTurn &&
    (latest?.user_messages.some((message) => matchesSendingText(message.text, sending.text)) ??
      false)
  ) {
    return true;
  }
  if (isTransientIdleInbox(projection.inbox, projection.active?.turn.turn_task_id, sending)) {
    return false;
  }
  return (
    projection.inbox?.messages.some((message) => matchesSendingText(message.text, sending.text)) ??
    false
  );
}

export function resetSendingForTests(): void {
  pending.clear();
  changed();
}
