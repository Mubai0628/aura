import type {
  PersonalInstructionsIssue,
  PersonalInstructionsView,
} from '@aura/contracts/generated';
import type { MemoryApiV1 } from '../../../shared/memory-api';

const instructionsCache = new WeakMap<MemoryApiV1, PersonalInstructionsView>();
const instructionsPrefetch = new WeakMap<MemoryApiV1, Promise<void>>();

function sameIssue(
  a: PersonalInstructionsIssue | null | undefined,
  b: PersonalInstructionsIssue | null | undefined,
): boolean {
  if (!a && !b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  switch (a.kind) {
    case 'too_large':
      return b.kind === 'too_large' && a.limit_bytes === b.limit_bytes;
    case 'secret':
      return b.kind === 'secret' && a.credential_kind === b.credential_kind;
    case 'unreadable':
      return b.kind === 'unreadable' && a.reason === b.reason;
  }
}

export function sameInstructions(
  a: PersonalInstructionsView | undefined,
  b: PersonalInstructionsView,
): boolean {
  if (!a) return false;
  return (
    a.directory === b.directory &&
    a.content === b.content &&
    a.can_edit === b.can_edit &&
    a.hash?.hex === b.hash?.hex &&
    a.previous_hash?.hex === b.previous_hash?.hex &&
    sameIssue(a.issue, b.issue)
  );
}

export function getCachedPersonalInstructions(
  api: MemoryApiV1 | undefined,
): PersonalInstructionsView | undefined {
  return api ? instructionsCache.get(api) : undefined;
}

export function setCachedPersonalInstructions(
  api: MemoryApiV1 | undefined,
  next: PersonalInstructionsView,
): void {
  if (api) instructionsCache.set(api, next);
}

/** Warms the AGENTS.md snapshot keyed by the preload memory bridge before opening the tab. */
export function prefetchPersonalInstructions(): void {
  const api = window.aura?.v1.memory;
  if (!api || instructionsCache.has(api) || instructionsPrefetch.has(api)) return;
  const task = api
    .invoke('memory.instructions.get', {})
    .then(
      (result) => {
        if (result.ok) instructionsCache.set(api, result.value);
      },
      () => undefined,
    )
    .finally(() => {
      if (instructionsPrefetch.get(api) === task) instructionsPrefetch.delete(api);
    });
  instructionsPrefetch.set(api, task);
}
