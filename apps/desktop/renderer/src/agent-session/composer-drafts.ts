import { useSyncExternalStore } from 'react';
import type { PermissionMode } from '@aura/contracts/generated';
import { isQuoteBlocks, type QuoteBlock } from './quote-reply/quote-block';

const KEY = 'aura.composer-drafts.v1';
export const EXTRA_DRAFT_KINDS = ['attachments', 'references', 'skills'] as const;
export type ExtraDraftKind = (typeof EXTRA_DRAFT_KINDS)[number];
export interface ComposerDraft {
  id: string;
  text: string;
  needsReview: boolean;
  /** Local edit identity only. It never authorizes a submission to Core. */
  submittedEdit?: string | undefined;
  workspaceId?: string;
  serverSessionId?: string;
  modelId?: string;
  permissionMode?: PermissionMode;
  allowSubagents?: boolean;
  /** Passages of the conversation replied to with 回复, sent before the words. */
  quotes?: QuoteBlock[];
  extraKinds?: ExtraDraftKind[];
}
const listeners = new Set<() => void>();
const navListeners = new Set<() => void>();
const pending = new Map<string, number>();
// An accepted slash command owns only the edit it was sent from. Keep this
// across remounts, but never persist an in-flight UI lock to disk.
const commands = new Map<string, { current: boolean }>();

export function claimDraftCommand(id: string) {
  if (commands.has(id)) return undefined;
  const claim = { current: true };
  commands.set(id, claim);
  return {
    ownsDraft: () => commands.get(id) === claim && claim.current,
    release: () => {
      if (commands.get(id) === claim) commands.delete(id);
    },
  };
}
export function invalidateDraftCommand(id: string) {
  const claim = commands.get(id);
  if (claim) claim.current = false;
}
let records: ComposerDraft[] | undefined;
let navSnapshot: ComposerDraft[] | undefined;
let navKey = '';
let unsaved = false;
function computeNavKey(list: ComposerDraft[]): string {
  return list
    .filter((item) => item.workspaceId || item.id.startsWith('draft_'))
    .map(
      (item) =>
        `${item.id}\0${item.workspaceId ?? ''}\0${item.serverSessionId ?? ''}\0${item.needsReview ? '1' : '0'}\0${item.modelId ?? ''}\0${item.permissionMode ?? ''}\0${item.allowSubagents === undefined ? '' : item.allowSubagents ? '1' : '0'}`,
    )
    .join('\n');
}
function readNav(): ComposerDraft[] {
  const all = read();
  if (navSnapshot === undefined) {
    navKey = computeNavKey(all);
    navSnapshot = all.filter((item) => item.workspaceId);
  }
  return navSnapshot;
}
function read(): ComposerDraft[] {
  if (records) return records;
  try {
    const value: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]');
    records = Array.isArray(value)
      ? value.filter(
          (item): item is ComposerDraft =>
            !!item &&
            typeof item === 'object' &&
            typeof item.id === 'string' &&
            typeof item.text === 'string' &&
            typeof item.needsReview === 'boolean' &&
            (item.submittedEdit === undefined || typeof item.submittedEdit === 'string') &&
            (item.workspaceId === undefined || typeof item.workspaceId === 'string') &&
            (item.serverSessionId === undefined || typeof item.serverSessionId === 'string') &&
            (item.modelId === undefined || typeof item.modelId === 'string') &&
            (item.permissionMode === undefined ||
              ['read_only', 'workspace_read_write', 'full_access'].includes(item.permissionMode)) &&
            (item.allowSubagents === undefined || typeof item.allowSubagents === 'boolean') &&
            (item.quotes === undefined || isQuoteBlocks(item.quotes)) &&
            (item.extraKinds === undefined ||
              (Array.isArray(item.extraKinds) &&
                item.extraKinds.every((kind: ExtraDraftKind) => EXTRA_DRAFT_KINDS.includes(kind)))),
        )
      : [];
  } catch {
    records = [];
  }
  return records;
}
/** A draft that holds something of the user's: words, quotes, an unconfirmed send or a session. */
const touched = (item: ComposerDraft) =>
  Boolean(
    item.text.trim() ||
    item.quotes?.length ||
    item.needsReview ||
    item.serverSessionId ||
    item.allowSubagents ||
    item.extraKinds?.length,
  );
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};
const subscribeNav = (listener: () => void) => {
  navListeners.add(listener);
  return () => {
    navListeners.delete(listener);
  };
};
function publish(next: ComposerDraft[]): boolean {
  records = next;
  const nextNavKey = computeNavKey(next);
  const navChanged = navSnapshot === undefined || nextNavKey !== navKey;
  if (navChanged) {
    navKey = nextNavKey;
    navSnapshot = next.filter((item) => item.workspaceId);
  }
  let saved = true;
  try {
    // An untouched local conversation has no durable record.
    localStorage.setItem(KEY, JSON.stringify(next.filter(touched)));
    unsaved = false;
  } catch {
    unsaved = true;
    saved = false;
  }
  for (const listener of listeners) listener();
  if (navChanged) {
    for (const listener of navListeners) listener();
  }
  return saved;
}
export const getComposerDraft = (id: string) => read().find((item) => item.id === id);
export const draftCount = () => read().filter(touched).length;
export function flushComposerDrafts(): void {
  if (pending.size) throw new Error('草稿附件处理中');
  if (unsaved) {
    localStorage.setItem(KEY, JSON.stringify(read().filter(touched)));
    unsaved = false;
  }
}
export const useComposerDrafts = () => useSyncExternalStore(subscribe, read, read);
export const useNavigationDrafts = () => useSyncExternalStore(subscribeNav, readNav, readNav);
export function updateComposerDraft(
  id: string,
  patch: Partial<Omit<ComposerDraft, 'id'>>,
): boolean {
  const previous = getComposerDraft(id);
  const next = { text: '', needsReview: false, ...previous, ...patch, id };
  // Comparing the words alone could clear a new draft with the same message or a
  // replacement attachment. An edit invalidates ownership even if it is undone later.
  if (next.text !== (previous?.text ?? '') || 'quotes' in patch || 'extraKinds' in patch) {
    invalidateDraftCommand(id);
    delete next.submittedEdit;
  }
  return publish([...read().filter((item) => item.id !== id), next]);
}
export function createLocalConversation(workspaceId: string): string {
  const id = `draft_${crypto.randomUUID()}`;
  updateComposerDraft(id, { workspaceId });
  return id;
}
export function removeComposerDraft(id: string): void {
  invalidateDraftCommand(id);
  publish(read().filter((item) => item.id !== id));
}
export function beginComposerDraftWork(id: string, workspaceId?: string): () => void {
  invalidateDraftCommand(id);
  pending.set(id, (pending.get(id) ?? 0) + 1);
  if (getComposerDraft(id)?.submittedEdit) updateComposerDraft(id, { submittedEdit: undefined });
  if (workspaceId && !getComposerDraft(id)) updateComposerDraft(id, { workspaceId });
  return () => {
    const remaining = (pending.get(id) ?? 1) - 1;
    if (remaining === 0) pending.delete(id);
    else pending.set(id, remaining);
  };
}
export function setDraftExtraPresent(
  id: string,
  kind: ExtraDraftKind,
  present: boolean,
  workspaceId?: string,
): boolean {
  const old = getComposerDraft(id);
  const kinds = old?.extraKinds ?? [];
  if (kinds.includes(kind) === present && !old?.submittedEdit) return true;
  return updateComposerDraft(id, {
    extraKinds: present ? [...new Set([...kinds, kind])] : kinds.filter((entry) => entry !== kind),
    ...(id.startsWith('draft_') && workspaceId && !old?.workspaceId ? { workspaceId } : {}),
  });
}
export function discardEmptyConversations(): void {
  publish(read().filter((item) => !item.workspaceId || touched(item) || pending.has(item.id)));
}
export function resetComposerDraftsForTests(): void {
  unsaved = false;
  records = undefined;
  navSnapshot = undefined;
  navKey = '';
  pending.clear();
  commands.clear();
}
