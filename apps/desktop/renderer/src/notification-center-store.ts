import { useCallback, useEffect, useRef, useState } from 'react';

export type NotificationTone = 'danger' | 'info' | 'success' | 'warning';

/** A button on a notice: the notice closes and `run` starts. */
export interface NotificationAction {
  label: string;
  run: () => void;
}

export interface NotificationInput {
  action?: NotificationAction;
  autoDismissMs?: number;
  dedupeKey: string;
  message: string;
  title: string;
  tone: NotificationTone;
}

export interface NotificationItem extends NotificationInput {
  id: string;
}

export function useNotificationCenter(autoDismissMs = 4_000) {
  const [items, setItems] = useState<NotificationItem[]>([]);
  const itemsRef = useRef<NotificationItem[]>([]);
  const nextId = useRef(0);
  const activeKeys = useRef(new Set<string>());
  const timers = useRef(new Map<string, number>());

  const dismiss = useCallback((id: string) => {
    const timer = timers.current.get(id);
    if (timer !== undefined) window.clearTimeout(timer);
    timers.current.delete(id);
    const removed = itemsRef.current.find((item) => item.id === id);
    if (removed === undefined) return;
    activeKeys.current.delete(removed.dedupeKey);
    const next = itemsRef.current.filter((item) => item.id !== id);
    itemsRef.current = next;
    setItems(next);
  }, []);

  const publish = useCallback(
    (input: NotificationInput) => {
      if (activeKeys.current.has(input.dedupeKey)) return;
      activeKeys.current.add(input.dedupeKey);
      nextId.current += 1;
      const id = `ui_notice_${nextId.current}`;
      const next = [...itemsRef.current, { ...input, id }];
      itemsRef.current = next;
      setItems(next);
      // A failure says what went wrong and what to do next, and a notice
      // with a button waits for it unless an explicit autoDismissMs is set;
      // every other notice leaves by itself.
      const delayMs =
        input.autoDismissMs !== undefined
          ? input.autoDismissMs
          : input.tone !== 'danger' && input.action === undefined
            ? autoDismissMs
            : 0;
      if (delayMs > 0) {
        timers.current.set(
          id,
          window.setTimeout(() => dismiss(id), delayMs),
        );
      }
    },
    [autoDismissMs, dismiss],
  );

  /** Withdraws active notices matching `predicate`, clearing their timers and dedupe keys immediately. */
  const withdrawWhere = useCallback((predicate: (item: NotificationItem) => boolean) => {
    const resolved = itemsRef.current.filter(predicate);
    if (resolved.length === 0) return;
    for (const item of resolved) {
      activeKeys.current.delete(item.dedupeKey);
      const timer = timers.current.get(item.id);
      if (timer !== undefined) window.clearTimeout(timer);
      timers.current.delete(item.id);
    }
    const removed = new Set(resolved);
    const next = itemsRef.current.filter((item) => !removed.has(item));
    itemsRef.current = next;
    setItems(next);
  }, []);

  /**
   * Withdraws the notices a state raised (their keys start with `prefix`) once that state is fine
   * again: a failure stays until it is closed, but not after the screen shows it was resolved.
   */
  const withdraw = useCallback(
    (prefix: string) => withdrawWhere((item) => item.dedupeKey.startsWith(prefix)),
    [withdrawWhere],
  );

  useEffect(
    () => () => {
      for (const timer of timers.current.values()) window.clearTimeout(timer);
      timers.current.clear();
      activeKeys.current.clear();
      itemsRef.current = [];
    },
    [],
  );

  return { dismiss, items, publish, withdraw, withdrawWhere };
}
