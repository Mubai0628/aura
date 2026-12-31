import { useLayoutEffect, useRef } from 'react';
import type { ExitAnswer } from '../../../shared/installer-exit';

type Blocker = 'recording' | 'editor' | 'busy';
const blockers = new Map<symbol, Blocker>();
const editors = new Set<(signal: AbortSignal) => Promise<ExitAnswer['result']>>();
let pause: { id: string; controller: AbortController; inert: boolean } | undefined;

export function useExitBlocker(reason: Blocker | false) {
  useLayoutEffect(() => {
    if (!reason) return;
    const key = Symbol();
    blockers.set(key, reason);
    return () => {
      blockers.delete(key);
    };
  }, [reason]);
}

export function useExitEditor(editor: (signal: AbortSignal) => Promise<ExitAnswer['result']>) {
  const latest = useRef(editor);
  useLayoutEffect(() => {
    latest.current = editor;
  });
  useLayoutEffect(() => {
    const save = (signal: AbortSignal) => latest.current(signal);
    editors.add(save);
    return () => {
      editors.delete(save);
    };
  }, []);
}

export function exitBlocker(): Blocker | undefined {
  return blockers.values().next().value;
}

export async function saveEditors(signal: AbortSignal): Promise<ExitAnswer['result']> {
  // Child dialogs register before their enclosing page. They own validation, saving and discard.
  for (const editor of [...editors]) {
    if (signal.aborted) return 'cancelled';
    if (!editors.has(editor)) continue;
    const result = await editor(signal);
    if (result !== 'ok') return result;
  }
  return signal.aborted ? 'cancelled' : 'ok';
}

export const submissionsPaused = () => pause !== undefined;

export function pauseWindow(id: string) {
  if (pause && pause.id !== id) return undefined;
  pause ??= { id, controller: new AbortController(), inert: document.body.inert };
  return pause.controller.signal;
}

export function resumeWindow(id?: string) {
  if (!pause || (id !== undefined && id !== pause.id)) return;
  const previous = pause;
  pause = undefined;
  document.body.inert = previous.inert;
  previous.controller.abort();
}
