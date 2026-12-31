import type { AgentSessionProjection, AgentUserMessageView } from '@aura/contracts/generated';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { clearMessageTextCache, pageCacheKey, writePageCache } from './message-text-cache';
import { Conversation } from './Conversation';

const selector = vi.hoisted(() => vi.fn());
vi.mock('../model-projection-store', () => ({ readSessionModelSelector: selector }));
const branch = vi.fn(),
  submit = vi.fn(),
  whole = vi.fn(),
  bind = vi.fn(),
  opened = vi.fn(),
  preview = vi.fn(),
  restore = vi.fn(),
  clipboard = vi.fn(),
  readAttachmentText = vi.fn();
const original = '第一次说的内容。';
const event = 'user-event';
const result = {
  session_id: 'made',
  workspace_id: 'ws',
  title: '分支：任务',
  origin: {
    source_session_id: 'session',
    source_title: '任务',
    source_turn_task_id: 'turn',
    turn_number: 1,
    created_at: '2026-12-13T09:00:00Z',
    before_user_event_id: event,
  },
};
const ok = <T,>(value: T) => ({ ok: true as const, value });
beforeEach(() => {
  vi.resetAllMocks();
  clearMessageTextCache();
  localStorage.clear();
  selector.mockImplementation(async (id: string) => ({
    payload: { selected_model_profile_id: id === 'made' ? null : 'model', binding_revision: '0' },
  }));
  branch.mockResolvedValue(ok(result));
  submit.mockResolvedValue(ok({}));
  bind.mockResolvedValue(ok({}));
  whole.mockResolvedValue(
    ok({
      from_offset: 0,
      total_bytes: new TextEncoder().encode(original).length,
      text: original,
      next_offset: null,
    }),
  );
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        branchSession: branch,
        submitAgentMessage: submit,
        setSessionModelBinding: bind,
        previewAgentChanges: preview,
        restoreAgentChanges: restore,
        readAgentMessageText: whole,
        readAttachmentText,
        writeClipboard: clipboard,
        readAgentToolActivity: vi.fn(async () =>
          ok({ session_id: 'session', next_before_call_id: null, calls: [] }),
        ),
      },
    },
  });
});
afterEach(cleanup);
function view(extra: Partial<AgentUserMessageView> = {}, changes: Record<string, unknown> = {}) {
  return {
    session_id: 'session',
    runtime_instance_id: 'run',
    active: null,
    turns: [
      {
        turn: {
          turn_task_id: 'turn',
          session_id: 'session',
          root_user_event_id: event,
          mode: 'normal',
          state: { state: 'completed', final_report: '原回答' },
          revision: '3',
          created_at: '2026-12-13T08:59:00Z',
          updated_at: '2026-12-13T09:00:00Z',
        },
        user_messages: [
          {
            text: original,
            total_bytes: new TextEncoder().encode(original).length,
            event_id: event,
            origin: { origin: 'user_input' },
            ...extra,
          },
        ],
        assistant_messages: [],
        ...changes,
      },
    ],
  } as unknown as AgentSessionProjection;
}
function show(projection = view(), readOnly = false) {
  const onOpenSession = vi.fn(() => true);
  render(
    <Conversation
      projection={projection}
      viewportRef={{ current: null }}
      onChanged={vi.fn()}
      loading={false}
      error={undefined}
      loadOlder={vi.fn()}
      loadTurnOlder={vi.fn()}
      title="任务"
      onBranched={opened}
      onOpenSession={onOpenSession}
      readOnly={readOnly}
    />,
  );
  return onOpenSession;
}
const pencil = () => screen.getByRole('button', { name: '编辑消息' });
const created = {
  path: 'new.ts',
  kind: 'created',
  can_restore: true,
  diff: '-hello',
  had_changes: false,
  keeps_edits: false,
};
const range = {
  revision: 'files-v1',
  entries: [created],
  gaps: [],
  review: {
    attempts: [],
    later_turns: 1,
    later_inputs: ['后来加的要求'],
    confirmed_through: 'later',
  },
};
const undone = {
  ...range,
  revision: 'files-v2',
  entries: [
    { ...created, kind: 'restored', can_restore: false, can_reapply: true, diff: '+hello' },
  ],
};

test('completed answers expose file undo and redo without starting a turn', async () => {
  preview.mockResolvedValue(ok(range));
  restore.mockResolvedValueOnce(ok(undone)).mockResolvedValueOnce(ok(range));
  show();
  const user = userEvent.setup();
  await user.click(screen.getByRole('button', { name: '查看改动' }));
  const dialog = within(await screen.findByRole('dialog', { name: '查看改动' }));
  await user.click(await dialog.findByText('new.ts'));
  await user.click(dialog.getByRole('button', { name: '回退所选改动' }));
  expect(restore).toHaveBeenCalledWith(
    expect.objectContaining({
      paths: ['new.ts'],
      revision: 'files-v1',
      confirmed_through: 'later',
    }),
  );
  await user.click(await dialog.findByText('new.ts'));
  await user.click(dialog.getByRole('button', { name: '重新应用所选改动' }));
  expect(restore).toHaveBeenLastCalledWith(
    expect.objectContaining({ paths: ['new.ts'], revision: 'files-v2', reapply: true }),
  );
  expect(submit).not.toHaveBeenCalled();
  expect(branch).not.toHaveBeenCalled();
});

test('sending an edit first offers two choices, Escape dismisses just the bubble', async () => {
  show();
  const { box, user, send } = await edit();
  await user.type(box, '保留');
  await user.click(send);
  expect(screen.getByRole('menuitem', { name: '回退并发送' })).toBeTruthy();
  expect(screen.getByRole('menuitem', { name: '在新分支发送' })).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).toBeNull();
  expect((box as HTMLTextAreaElement).value).toContain('保留');
  expect(branch).not.toHaveBeenCalled();
  expect(restore).not.toHaveBeenCalled();
  expect(submit).not.toHaveBeenCalled();
});

test('an edited message checks the selected suffix and restores it before sending once', async () => {
  preview.mockResolvedValue(ok(range));
  restore.mockResolvedValueOnce(ok(undone));
  show();
  const { box, user, send } = await edit();
  await user.type(box, '改');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '回退并发送' }));
  const dialog = within(await screen.findByRole('dialog', { name: '回退并发送' }));
  expect(preview).toHaveBeenCalledExactlyOnceWith({
    session_id: 'session',
    turn_task_id: 'turn',
    since_user_event_id: event,
  });
  expect(await dialog.findByText('后来加的要求')).toBeTruthy();
  expect(branch).not.toHaveBeenCalled();
  expect(restore).not.toHaveBeenCalled();
  await user.click(dialog.getByText('new.ts'));
  const confirm = dialog.getByRole('button', { name: '回退并发送' });
  fireEvent.click(confirm);
  fireEvent.click(confirm);
  await waitFor(() => expect(opened).toHaveBeenCalledOnce());
  expect(restore).toHaveBeenCalledExactlyOnceWith({
    session_id: 'session',
    turn_task_id: 'turn',
    since_user_event_id: event,
    revision: 'files-v1',
    paths: ['new.ts'],
    confirmed_through: 'later',
  });
  expect(restore.mock.invocationCallOrder[0]!).toBeLessThan(branch.mock.invocationCallOrder[0]!);
  expect(submit).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ text: original + '改', session_id: 'made' }),
  );
});

test('matching file bytes without a verified rollback receipt do not authorize sending', async () => {
  preview.mockResolvedValue(ok(range));
  restore.mockResolvedValue(
    ok({
      ...undone,
      entries: [
        { ...undone.entries[0], can_reapply: false, reason: '写入回执不完整，请核对文件。' },
      ],
    }),
  );
  show();
  const { box, user, send } = await edit();
  await user.type(box, '改');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '回退并发送' }));
  const dialog = within(await screen.findByRole('dialog', { name: '回退并发送' }));
  await user.click(await dialog.findByText('new.ts'));
  await user.click(dialog.getByRole('button', { name: '回退并发送' }));
  await waitFor(() => expect(restore).toHaveBeenCalledOnce());
  expect(branch).not.toHaveBeenCalled();
  expect(submit).not.toHaveBeenCalled();
  await dialog.findByRole('alert');
});

test('a lost rollback receipt leaves the edit intact without a branch or resubmission', async () => {
  preview.mockResolvedValue(ok(range));
  restore.mockResolvedValue({ ok: false, error: { code: 'ipc.transport_lost' } });
  show();
  const { box, user, send } = await edit();
  await user.type(box, '改');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '回退并发送' }));
  const dialog = within(await screen.findByRole('dialog', { name: '回退并发送' }));
  await user.click(await dialog.findByText('new.ts'));
  await user.click(dialog.getByRole('button', { name: '回退并发送' }));
  await dialog.findByRole('alert');
  await user.click(dialog.getByRole('button', { name: '关闭' }));
  expect((box as HTMLTextAreaElement).value).toContain('改');
  expect(restore).toHaveBeenCalledOnce();
  expect(branch).not.toHaveBeenCalled();
  expect(submit).not.toHaveBeenCalled();
});
async function edit() {
  const user = userEvent.setup();
  await user.click(pencil());
  const box = await screen.findByRole('textbox', { name: '编辑消息' });
  const form = within(box.closest('form')!);
  return {
    user,
    box,
    send: form.getByRole('button', { name: '发送' }),
    cancel: form.getByRole('button', { name: '取消' }),
  };
}
test('edit is beside copy, opens at the original message and cancellation leaves the answer and branch count alone', async () => {
  show();
  expect(pencil().parentElement).toBe(
    screen.getByRole('button', { name: '复制消息' }).parentElement,
  );
  const { user, box, cancel } = await edit();
  expect(box.closest('.agent-turn')?.getAttribute('data-turn-id')).toBe('turn');
  expect((box as HTMLTextAreaElement).value).toBe(original);
  await user.type(box, '修改');
  await user.click(cancel);
  expect(document.activeElement).toBe(pencil());
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.getByText(original)).toBeTruthy();
  expect(screen.getByText('原回答')).toBeTruthy();
  expect(branch).not.toHaveBeenCalled();
  expect(submit).not.toHaveBeenCalled();
});
test('loads a paged user message in full and submits to a new branch once, preserving IME and newlines', async () => {
  show(view({ text: '第一次' }));
  const { box, user, send } = await edit();
  await waitFor(() => expect((box as HTMLTextAreaElement).value).toBe(original));
  expect(whole).toHaveBeenCalledWith(
    expect.objectContaining({ session_id: 'session', source: { kind: 'user', event_id: event } }),
  );
  await user.clear(box);
  expect(send.hasAttribute('disabled')).toBe(true);
  await user.type(box, '新版{Shift>}{Enter}{/Shift}第二行');
  fireEvent.keyDown(box, { key: 'Enter', isComposing: true });
  expect(branch).not.toHaveBeenCalled();
  fireEvent.click(send);
  const branchChoice = screen.getByRole('menuitem', { name: '在新分支发送' });
  fireEvent.click(branchChoice);
  fireEvent.click(branchChoice);
  await waitFor(() => expect(opened).toHaveBeenCalledTimes(1));
  expect(branch).toHaveBeenCalledExactlyOnceWith({
    session_id: 'session',
    turn_task_id: 'turn',
    before_user_event_id: event,
  });
  expect(bind).toHaveBeenCalledWith({
    session_id: 'made',
    model_profile_id: 'model',
    expected_revision: '0',
  });
  expect(submit).toHaveBeenCalledExactlyOnceWith({
    session_id: 'made',
    destination: { lane: 'next_turn' },
    text: '新版\n第二行',
  });
  expect(restore).not.toHaveBeenCalled();
});
test('a sealed long message already shown can be edited without waiting for an IPC reread', async () => {
  const size = new TextEncoder().encode(original).length;
  writePageCache(pageCacheKey('session:user:user-event', 'v1', size), original);
  whole.mockRejectedValue(new Error('offline'));
  show(view({ text: '第一次', sealed_revision: 'v1' }));
  const { box, cancel, user } = await edit();
  expect((box as HTMLTextAreaElement).value).toBe(original);
  expect(whole).not.toHaveBeenCalled();
  await user.click(cancel);
  expect(screen.getByText(original)).toBeTruthy();
});
test('first-turn edit exposes the source link even if the branch has no imported turns', async () => {
  const open = show({ ...view(), branch_origin: result.origin });
  await userEvent.click(screen.getByRole('button', { name: '打开原会话' }));
  expect(open).toHaveBeenCalledWith('session');
});
test('a rejected send retains edited text and retries on the same branch', async () => {
  submit.mockResolvedValueOnce({
    ok: false,
    error: { message: 'agent.model_binding_required', code: 'agent.model_binding_required' },
  });
  show();
  const { box, user, send } = await edit();
  await user.clear(box);
  await user.type(box, '保留修改{Enter}');
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await screen.findByRole('alert');
  expect(opened).not.toHaveBeenCalled();
  expect((box as HTMLTextAreaElement).value).toBe('保留修改');
  await user.click(send);
  await waitFor(() => expect(opened).toHaveBeenCalledTimes(1));
  expect(branch).toHaveBeenCalledTimes(1);
  expect(submit).toHaveBeenCalledTimes(2);
});
test('loss of an acknowledgement never offers a blind resend', async () => {
  submit.mockRejectedValueOnce(new Error('disconnected'));
  show();
  const { user, box, send } = await edit();
  await user.type(box, '改');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await screen.findByRole('alert');
  expect(send.hasAttribute('disabled')).toBe(true);
  expect(submit).toHaveBeenCalledTimes(1);
  expect(opened).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '打开分支' }));
  expect(opened).toHaveBeenCalledWith(result);
});
test('does not branch with a truncated preview or send under an unconfirmed model', async () => {
  whole.mockResolvedValue(ok({ from_offset: 0, total_bytes: 3, text: '第', next_offset: null }));
  show(view({ text: '第' }));
  const user = userEvent.setup();
  await user.click(pencil());
  await screen.findByRole('alert');
  expect(branch).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '取消' }));
  whole.mockResolvedValue(
    ok({
      from_offset: 0,
      total_bytes: new TextEncoder().encode(original).length,
      text: original,
      next_offset: null,
    }),
  );
  bind.mockResolvedValueOnce({ ok: false, error: { message: 'inactive' } });
  const { box, send } = await edit();
  await user.type(box, '修改');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await screen.findByRole('alert');
  expect(submit).not.toHaveBeenCalled();
});
test('preserves a recorded text file, workspace reference and chosen skill', async () => {
  readAttachmentText.mockResolvedValue(ok({ text: '原始文本' }));
  show(
    view({
      attachments: [{ kind: 'text', artifact_id: 'a', byte_length: 12, name: 'memo.txt' }],
      references: [{ kind: 'file', label: 'doc/a.md' }],
      skills: [{ name: 'check', skill_id: 'chosen', fingerprint: 'value' } as never],
    }),
  );
  const { box, send, user } = await edit();
  await user.type(box, '再次');
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await waitFor(() => expect(submit).toHaveBeenCalledTimes(1));
  expect(submit).toHaveBeenCalledWith(
    expect.objectContaining({
      skill_ids: ['chosen'],
      references: [{ kind: 'workspace_path', path: 'doc/a.md' }],
      attachments: [{ kind: 'text', name: 'memo.txt', text: '原始文本' }],
    }),
  );
});
test('a read-only conversation cannot edit or resend another user’s messages', () => {
  show(view(), true);
  expect(screen.queryByRole('button', { name: '编辑消息' })).toBeNull();
});
test('continue and inspect appear together below the stopped response without a separate button panel', () => {
  show(
    view(
      {},
      {
        turn: { ...view().turns[0]!.turn, state: { state: 'cancelled' } },
        next_messages: { before_user_event_id: 'earlier' },
      },
    ),
  );
  const footer = within(document.querySelector('.agent-turn-footer')! as HTMLElement);
  expect(footer.getByRole('button', { name: '继续' })).toBeTruthy();
  expect(footer.getByRole('button', { name: '查看改动' })).toBeTruthy();
});

test('an uncertain branch result or an inclusive branch never resends the old turn', async () => {
  branch
    .mockResolvedValueOnce({
      ok: false,
      error: { code: 'command.outcome_unknown', terminal: 'failed' },
    })
    .mockResolvedValueOnce(
      ok({ ...result, origin: { ...result.origin, before_user_event_id: null } }),
    );
  show();
  for (const call of [1, 2]) {
    const { user, send, cancel } = await edit();
    await user.click(send);
    await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
    await waitFor(() => expect(branch).toHaveBeenCalledTimes(call));
    expect(submit).not.toHaveBeenCalled();
    expect(screen.getByRole('alert')).toBeTruthy();
    expect(send.hasAttribute('disabled')).toBe(true);
    await user.click(cancel);
  }
});
test('never forwards a session label or external grant, but permits explicit removal', async () => {
  show(
    view({
      references: [{ kind: 'session', label: '辅助会话' }],
      attachments: [
        {
          kind: 'external_file',
          external_grant_id: 'grant',
          name: 'memo.txt',
          path: 'D:/outside/memo.txt',
          byte_length: 16,
        },
      ],
    }),
  );
  const { user, send, box } = await edit();
  expect(send.hasAttribute('disabled')).toBe(true);
  await user.type(box, '改动{Enter}');
  expect(branch).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '移除 memo.txt' }));
  expect(send.hasAttribute('disabled')).toBe(true);
  await user.click(screen.getByRole('button', { name: '移除 辅助会话' }));
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await waitFor(() => expect(submit).toHaveBeenCalledTimes(1));
  expect(submit).toHaveBeenCalledWith({
    session_id: 'made',
    text: original + '改动',
    destination: { lane: 'next_turn' },
  });
});
test('messages from plugins, peer tasks or automatic recovery cannot be edited as user input', () => {
  for (const source of [
    view({ sender: { plugin: 'fixture' } }),
    view({}, { peer_input: { delivery_id: event, text: '协作', source_session_id: 'peer' } }),
    view({}, { source: { kind: 'recover' } }),
  ]) {
    show(source);
    expect(screen.queryByRole('button', { name: '编辑消息' })).toBeNull();
    cleanup();
  }
});
test('an unreadable attachment is actionable before any branch is created', async () => {
  readAttachmentText.mockResolvedValue(ok({ text: '部分' }));
  show(
    view({ attachments: [{ kind: 'text', name: 'memo.txt', byte_length: 12, artifact_id: 'a' }] }),
  );
  const { user, send } = await edit();
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await screen.findByRole('alert');
  expect(branch).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '移除 memo.txt' }));
  await user.click(send);
  await user.click(screen.getByRole('menuitem', { name: '在新分支发送' }));
  await waitFor(() => expect(submit).toHaveBeenCalledTimes(1));
  expect(submit.mock.calls[0]![0].attachments).toBeUndefined();
});
