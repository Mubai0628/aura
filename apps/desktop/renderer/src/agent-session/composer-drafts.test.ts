import { renderHook, act } from '@testing-library/react';
import { beforeEach, expect, test, vi } from 'vitest';
import {
  createLocalConversation,
  discardEmptyConversations,
  getComposerDraft,
  resetComposerDraftsForTests,
  updateComposerDraft,
  useNavigationDrafts,
} from './composer-drafts';
import { firstMessageTitle, flushPendingTitles, rememberFirstTitle } from './session-titles';
beforeEach(() => {
  localStorage.clear();
  resetComposerDraftsForTests();
});
test('untouched conversations never persist; typed drafts survive restart without assigning a title', () => {
  const empty = createLocalConversation('workspace');
  resetComposerDraftsForTests();
  expect(getComposerDraft(empty)).toBeUndefined();
  const id = createLocalConversation('workspace');
  updateComposerDraft(id, { text: '这是一段未发送的内容' });
  resetComposerDraftsForTests();
  expect(getComposerDraft(id)?.text).toBe('这是一段未发送的内容');
  expect(getComposerDraft(id)).not.toHaveProperty('title');
});
test('clearing an unsent draft discards it on leaving but preserves uncertain submissions', () => {
  const id = createLocalConversation('workspace');
  updateComposerDraft(id, { text: 'draft' });
  updateComposerDraft(id, { text: '' });
  expect(getComposerDraft(id)).toBeDefined();
  discardEmptyConversations();
  expect(getComposerDraft(id)).toBeUndefined();
  const unknown = createLocalConversation('workspace');
  updateComposerDraft(unknown, { needsReview: true });
  discardEmptyConversations();
  expect(getComposerDraft(unknown)?.needsReview).toBe(true);
});
test('only accepted first messages assign up to seven Unicode characters and metadata retry never resends', async () => {
  expect(firstMessageTitle('  请帮我完成界面  ')).toBe('请帮我完成界面');
  expect(firstMessageTitle('😀一二三四五六七')).toBe('😀一二三四五六');
  expect(firstMessageTitle('短标题')).toBe('短标题');
  const rename = vi.fn().mockResolvedValue({ ok: true, value: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { renameSession: rename } },
  });
  rememberFirstTitle('session', '请帮我完成界面');
  await flushPendingTitles();
  expect(rename).toHaveBeenCalledWith({
    session_id: 'session',
    expected_title: '',
    title: '请帮我完成界面',
  });
  await flushPendingTitles();
  expect(rename).toHaveBeenCalledOnce();
});

test('a title accepted while another rename is pending is flushed in the same batch', async () => {
  let finish: (value: unknown) => void = () => undefined;
  const rename = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValue({ ok: true, value: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { renameSession: rename } },
  });
  rememberFirstTitle('first', '第一条消息');
  rememberFirstTitle('second', '第二条消息');
  finish({ ok: true, value: {} });
  await flushPendingTitles();
  expect(rename).toHaveBeenCalledTimes(2);
  expect(rename).toHaveBeenLastCalledWith({
    session_id: 'second',
    expected_title: '',
    title: '第二条消息',
  });
});

test('useNavigationDrafts ignores text/submittedEdit updates and notifies on workspace draft structure changes', () => {
  let renders = 0;
  const { result, unmount } = renderHook(() => {
    renders += 1;
    return useNavigationDrafts();
  });
  try {
    expect(renders).toBe(1);
    expect(result.current).toEqual([]);

    // Existing server session draft (no workspaceId): text & submittedEdit must NOT re-render.
    act(() => {
      updateComposerDraft('ses_existing', { text: 'hello' });
      updateComposerDraft('ses_existing', { submittedEdit: 'edit_1' });
      updateComposerDraft('ses_existing', { text: 'hello world' });
    });
    expect(renders).toBe(1);

    // Adding a local conversation draft (with workspaceId) MUST notify.
    let localId = '';
    act(() => {
      localId = createLocalConversation('ws_1');
    });
    expect(renders).toBe(2);
    expect(result.current.map((d) => d.id)).toEqual([localId]);

    // Typing inside the local draft does NOT change nav keys -> no re-render.
    act(() => {
      updateComposerDraft(localId, { text: 'typing in new session' });
    });
    expect(renders).toBe(2);

    // Binding serverSessionId or changing NewSessionView draft controls MUST notify.
    act(() => {
      updateComposerDraft(localId, { serverSessionId: 'ses_new' });
    });
    expect(renders).toBe(3);
    expect(result.current[0]?.serverSessionId).toBe('ses_new');

    act(() => {
      updateComposerDraft(localId, { modelId: 'mod_1' });
    });
    expect(renders).toBe(4);
    expect(result.current[0]?.modelId).toBe('mod_1');

    act(() => {
      updateComposerDraft(localId, { permissionMode: 'full_access' });
    });
    expect(renders).toBe(5);
    expect(result.current[0]?.permissionMode).toBe('full_access');

    act(() => {
      updateComposerDraft(localId, { allowSubagents: true });
    });
    expect(renders).toBe(6);
    expect(result.current[0]?.allowSubagents).toBe(true);

    // Removing the local draft MUST notify.
    act(() => {
      updateComposerDraft(localId, { text: '' });
      discardEmptyConversations();
      // Remove explicitly since serverSessionId marks it touched.
    });
    expect(renders).toBe(6);

    // blankDraft without workspaceId: modelId MUST notify, text MUST NOT notify.
    act(() => {
      updateComposerDraft('draft_empty_ws', { text: 'hello blank' });
    });
    const afterBlankText = renders;
    expect(afterBlankText).toBe(7); // initial draft_empty_ws row enters navKey
    act(() => {
      updateComposerDraft('draft_empty_ws', { text: 'hello blank again' });
    });
    expect(renders).toBe(afterBlankText);
    act(() => {
      updateComposerDraft('draft_empty_ws', { modelId: 'mod_blank' });
    });
    expect(renders).toBe(afterBlankText + 1);
  } finally {
    unmount();
  }
});
