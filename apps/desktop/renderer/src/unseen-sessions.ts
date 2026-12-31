import { useSyncExternalStore } from 'react';
import type { UnseenNoticeKind } from '../../shared/notifications';

/** The conversations with a notification the user has not looked at, as Main has them. */
export type UnseenSessions = ReadonlySet<string>;
/** Each unseen conversation paired with the kind of notification it raised. */
export type UnseenSessionDetails = ReadonlyMap<string, UnseenNoticeKind>;

const NONE: UnseenSessions = new Set();
const NO_DETAILS: UnseenSessionDetails = new Map();

// One subscription to Main for every part of the window that shows it, while any of them is shown.
let known: UnseenSessions = NONE;
let knownDetails: UnseenSessionDetails = NO_DETAILS;
const listeners = new Set<() => void>();
let stop: (() => void) | undefined;

function emit(nextDetails: Map<string, UnseenNoticeKind>): void {
  knownDetails = nextDetails;
  known = new Set(nextDetails.keys());
  for (const each of listeners) each();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  if (listeners.size === 1) {
    const notifications = window.aura?.v1?.notifications;
    if (notifications?.onUnseenDetails) {
      stop = notifications.onUnseenDetails((entries) => {
        emit(new Map(entries.map((entry) => [entry.sessionId, entry.kind])));
      });
    } else {
      stop = notifications?.onUnseenSessions?.((sessionIds) => {
        emit(new Map(sessionIds.map((sessionId) => [sessionId, 'completed'])));
      });
    }
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size > 0) return;
    stop?.();
    stop = undefined;
    known = NONE;
    knownDetails = NO_DETAILS;
  };
}

/**
 * The conversations whose notification (a finished task, an approval, a question) the user has
 * not looked at: marked in the sidebar as the badge on the taskbar button marks Aura, and gone
 * with it once each has been in front.
 */
export function useUnseenSessions(): UnseenSessions {
  return useSyncExternalStore(subscribe, () => known);
}

/** Conversations with unseen notifications and each conversation's notice kind. */
export function useUnseenSessionDetails(): UnseenSessionDetails {
  return useSyncExternalStore(subscribe, () => knownDetails);
}
