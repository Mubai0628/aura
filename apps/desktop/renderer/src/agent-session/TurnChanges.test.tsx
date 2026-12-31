import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { AgentTurnView } from '@aura/contracts/generated';
import { ContinueButton } from './TurnContinuation';
import { continuable } from './turn-continuation';

const resume = vi.fn();
const inspect = vi.fn();
const restore = vi.fn();
const changed = vi.fn();
const identity = { session_id: 'current', turn_task_id: 'latest' };
const request = { ...identity, root_user_event_id: 'root', expected_revision: '7' };
const item = {
  turn: {
    ...identity,
    state: { state: 'cancelled', reason: 'agent.cancelled' },
    root_user_event_id: 'root',
    revision: '7',
    mode: 'normal',
  },
  assistant_messages: [{ tool_call_ids: ['operation'] }],
} as unknown as AgentTurnView;

const tracked = {
  path: 'src/表单.tsx',
  kind: 'changed',
  had_changes: true,
  keeps_edits: true,
  can_restore: true,
  diff: '@@ -1 +1 @@\n-old\n+new',
};
const created = {
  ...tracked,
  path: 'new.ts',
  kind: 'created',
  keeps_edits: false,
  had_changes: false,
};
const conflict = {
  ...tracked,
  path: 'notes.md',
  kind: 'conflict',
  can_restore: false,
  reason: '有其他改动重叠。',
};
const preview = {
  revision: 'preview-1',
  entries: [tracked, created, conflict],
  gaps: ['命令的其他写入未记录。'],
};
const restored = { ...tracked, kind: 'restored', can_restore: false, can_reapply: true };
beforeEach(() => {
  resume.mockReset().mockResolvedValue({ ok: true, value: {} });
  inspect.mockReset().mockResolvedValue({ ok: true, value: preview });
  restore.mockReset().mockResolvedValue({
    ok: true,
    value: { ...preview, revision: 'preview-2', entries: [restored, created, conflict] },
  });
  changed.mockReset();
  vi.stubGlobal('aura', {
    v1: {
      continueAgent: resume,
      previewAgentChanges: inspect,
      restoreAgentChanges: restore,
    },
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function controls() {
  render(
    <>
      <ContinueButton item={item} onChanged={changed} />
      <ContinueButton item={item} onChanged={changed} composer />
    </>,
  );
}

async function open() {
  controls();
  expect(inspect).not.toHaveBeenCalled();
  const user = userEvent.setup();
  await user.click(screen.getByRole('button', { name: '查看改动' }));
  const dialog = within(await screen.findByRole('dialog', { name: '查看改动' }));
  return { user, dialog };
}

test('the whole row toggles once, focus previews without selecting, and select all skips conflicts', async () => {
  const { user, dialog } = await open();
  const files = within(await dialog.findByRole('list', { name: '本次文件改动' }));
  const pane = within(dialog.getByRole('region', { name: '回退预览' }));
  expect(dialog.queryByText(/继续时默认保留当前文件/u)).toBeNull();
  expect(pane.getByLabelText('差异 ' + tracked.path)).toBeTruthy();
  expect(files.queryByLabelText('差异 ' + tracked.path)).toBeNull();
  const checked = files.getByRole('checkbox', { name: tracked.path }) as HTMLInputElement;
  await user.click(checked);
  const all = dialog.getByRole('checkbox', { name: '全选文件' }) as HTMLInputElement;
  expect(all.indeterminate).toBe(true);
  const next = files.getByRole('checkbox', { name: created.path }) as HTMLInputElement;
  await user.tab();
  expect(document.activeElement).toBe(next);
  expect(pane.queryByLabelText('差异 ' + tracked.path)).toBeNull();
  expect(pane.getByLabelText('差异 ' + created.path)).toBeTruthy();
  expect(checked.checked).toBe(true);
  expect(next.checked).toBe(false);
  await user.click(files.getByText(created.path));
  expect(next.checked).toBe(true);
  expect(all.checked).toBe(true);
  await user.click(files.getByText('新建'));
  expect(next.checked).toBe(false);
  await user.click(all);
  expect(next.checked).toBe(true);
  expect((files.getByRole('checkbox', { name: conflict.path }) as HTMLInputElement).checked).toBe(
    false,
  );
  await user.click(all);
  expect(checked.checked || next.checked).toBe(false);
  await user.click(files.getByRole('button', { name: '查看差异 ' + conflict.path }));
  expect(pane.getByText(conflict.reason)).toBeTruthy();
  expect(restore).not.toHaveBeenCalled();
});

test('selection works across long lists and shift-click selects a continuous range', async () => {
  const entries = Array.from({ length: 67 }, (_, i) => ({ ...created, path: 'file-' + i + '.ts' }));
  inspect.mockResolvedValueOnce({ ok: true, value: { ...preview, entries } });
  const { user, dialog } = await open();
  await user.click(dialog.getByText('file-1.ts'));
  await user.keyboard('{Shift>}');
  await user.click(dialog.getByText('file-4.ts'));
  await user.keyboard('{/Shift}');
  expect(dialog.getByText('已选 4 项')).toBeTruthy();
  await user.click(dialog.getByRole('checkbox', { name: '全选文件' }));
  expect(dialog.getByText('已选 67 项')).toBeTruthy();
  await user.click(dialog.getByRole('button', { name: '回退所选改动并继续' }));
  expect(restore).toHaveBeenCalledWith(
    expect.objectContaining({ paths: entries.map((e) => e.path) }),
  );
  expect(resume).not.toHaveBeenCalled();
});

test('the separator keeps both panes usable and supports keyboard bounds', async () => {
  const { user, dialog } = await open();
  const divider = dialog.getByRole('separator', { name: '调整文件列表宽度' });
  const get = (field: string) => Number(divider.getAttribute('aria-value' + field));
  const original = get('now');
  divider.focus();
  await user.keyboard('{ArrowRight}');
  expect(get('now')).toBeGreaterThan(original);
  await user.keyboard('{End}{ArrowRight}');
  expect(get('now')).toBe(get('max'));
  await user.keyboard('{Home}{ArrowLeft}');
  expect(get('now')).toBe(get('min'));
  expect(get('min')).toBeGreaterThan(0);
});

test('cache hits stay inside input and missing receipts never count as zero cost', async () => {
  const row = {
    turn_task_id: identity.turn_task_id,
    sent: 4,
    metered: 4,
    input_tokens: 810635,
    output_tokens: 56502,
    cached_input_tokens: 439936,
    completed_operations: 3,
    uncertain_operations: 1,
  };
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      review: {
        confirmed_through: identity.turn_task_id,
        later_turns: 0,
        later_inputs: [],
        attempts: [
          { ...row, agent_run_id: 'a' },
          {
            ...row,
            agent_run_id: 'b',
            sent: 1,
            metered: 0,
            input_tokens: 0,
            output_tokens: 0,
            cached_input_tokens: 0,
          },
        ],
      },
    },
  });
  const { dialog, user } = await open();
  expect(dialog.getByText('867,137 tokens')).toBeTruthy();
  expect(dialog.getAllByText('54.3%').length).toBeGreaterThan(0);
  await user.click(dialog.getByText('分次用量'));
  expect(dialog.getAllByText('1 次请求尚无用量回执').length).toBeGreaterThan(0);
  expect(dialog.getByRole('img', { name: /输入 —.*输出 —/u })).toBeTruthy();
});

test('a live interrupted command allows only selected file recovery and links to process inspection', async () => {
  const review = {
    later_turns: 0,
    confirmed_through: identity.turn_task_id,
    attempts: [
      {
        agent_run_id: 'prior',
        turn_task_id: identity.turn_task_id,
        input_tokens: 10,
        output_tokens: 3,
        cached_input_tokens: 0,
        completed_operations: 1,
        uncertain_operations: 1,
        sent: 1,
        metered: 1,
      },
    ],
    interruption: {
      commands: [
        {
          tool_call_id: 'call-live',
          shell: 'powershell',
          script: 'npm run watch',
          process_id: 2048,
          process_state: 'running',
        },
      ],
    },
  };
  inspect.mockResolvedValueOnce({ ok: true, value: { ...preview, review } });
  restore.mockResolvedValueOnce({
    ok: true,
    value: { ...preview, review, entries: [restored, created] },
  });
  const { user, dialog } = await open();
  expect(dialog.queryByRole('button', { name: /并继续/u })).toBeNull();
  expect(dialog.getByRole('button', { name: '查看运行中的进程' })).toBeTruthy();
  const tokens = dialog.getByRole('img', { name: /输入 10.*输出 3.*缓存命中 0/u });
  expect(tokens).toBeTruthy();
  expect(dialog.getByRole('img', { name: /已确认 1.*待核对 1/u })).toBeTruthy();
  await user.click(dialog.getByRole('checkbox', { name: tracked.path }));
  await user.click(dialog.getByRole('button', { name: '仅回退所选改动' }));
  await dialog.findByText('已回退');
  expect(restore).toHaveBeenCalledExactlyOnceWith({
    ...identity,
    revision: preview.revision,
    paths: [tracked.path],
  });
  expect(resume).not.toHaveBeenCalled();
  expect(changed).toHaveBeenCalledOnce();
});

test('when no files are restorable, hides dead checkboxes and explains why in read-only mode', async () => {
  const lockedEntry = {
    ...tracked,
    can_restore: false,
    reason: '仍有操作未结束或写入结果待核对，暂时不能回退。',
  };
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      entries: [lockedEntry],
      review: {
        later_turns: 0,
        confirmed_through: identity.turn_task_id,
        later_inputs: [],
        attempts: [
          {
            agent_run_id: 'prior',
            turn_task_id: identity.turn_task_id,
            input_tokens: 10,
            output_tokens: 3,
            cached_input_tokens: 0,
            completed_operations: 1,
            uncertain_operations: 10,
            sent: 1,
            metered: 1,
          },
        ],
      },
    },
  });
  const { user, dialog } = await open();
  expect(dialog.queryByRole('checkbox')).toBeNull();
  expect(dialog.getByText(/仅查看/u)).toBeTruthy();
  expect(dialog.getByRole('note').textContent).toContain('10 项操作在中断时未确认');
  await user.click(dialog.getByRole('button', { name: '保留当前文件并继续' }));
  expect(resume).toHaveBeenCalledWith(request);
});

test('partial selection labels select-all count and gives disabled rows a tooltip reason', async () => {
  const { dialog } = await open();
  expect(dialog.getByText('全选可回退项')).toBeTruthy();
  expect(dialog.getByText('2 / 3 个文件')).toBeTruthy();
  const blockedCheckbox = dialog.getByRole('checkbox', { name: conflict.path });
  expect(blockedCheckbox.getAttribute('title')).toBe(conflict.reason);
});

test('large reverse changes keep every line with bounded markup and label the two versions', async () => {
  const diff =
    '--- original\n+++ modified\n@@ -1,2000 +1 @@\n' +
    Array.from({ length: 2000 }, (_, i) => '-old' + i).join('\n') +
    '\n+kept\n';
  inspect.mockResolvedValueOnce({
    ok: true,
    value: { ...preview, entries: [{ ...tracked, diff }] },
  });
  const { dialog } = await open();
  const patch = dialog.getByLabelText('差异 ' + tracked.path);
  expect(patch.textContent).toContain('-old0\n-old1');
  expect(patch.textContent).toContain('-old1999');
  expect(patch.textContent).toContain('+kept');
  expect(patch.textContent).toContain('当前');
  expect(patch.textContent).toContain('回退后');
  expect(patch.childElementCount).toBeLessThan(10);
});

test('both continue buttons share the in-flight request and keep files by default', async () => {
  let finish = () => {};
  resume.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve({ ok: true, value: {} });
      }),
  );
  controls();
  const [inline, composer] = screen.getAllByRole('button', { name: '继续' });
  fireEvent.click(composer!);
  fireEvent.click(inline!);
  fireEvent.click(composer!);
  expect(resume).toHaveBeenCalledTimes(1);
  expect(resume).toHaveBeenCalledWith(request);
  expect(restore).not.toHaveBeenCalled();
  expect(inspect).not.toHaveBeenCalled();
  await act(async () => finish());
  expect(changed).toHaveBeenCalledTimes(1);
});

test('reviews a reverse diff and restores only explicitly selected eligible paths before continuing', async () => {
  const { user, dialog } = await open();
  expect(inspect).toHaveBeenCalledWith(identity);
  expect(dialog.getByText(preview.gaps[0]!)).toBeTruthy();
  await user.click(dialog.getByRole('button', { name: '查看差异 ' + conflict.path }));
  expect(dialog.getByText(conflict.reason)).toBeTruthy();
  const select = dialog.getByRole('checkbox', { name: tracked.path }) as HTMLInputElement;
  expect(select.checked).toBe(false);
  expect((dialog.getByRole('checkbox', { name: conflict.path }) as HTMLInputElement).disabled).toBe(
    true,
  );
  const submit = dialog.getByRole('button', { name: '回退所选改动并继续' }) as HTMLButtonElement;
  expect(submit.disabled).toBe(true);
  await user.hover(dialog.getByText(tracked.path));
  expect(dialog.getByText('+new')).toBeTruthy();
  await user.click(select);
  await user.click(submit);
  await waitFor(() => expect(resume).toHaveBeenCalledWith(request));
  expect(restore).toHaveBeenCalledWith({
    ...identity,
    revision: preview.revision,
    paths: [tracked.path],
  });
  expect(restore.mock.invocationCallOrder[0]!).toBeLessThan(resume.mock.invocationCallOrder[0]!);
});

test('partial recovery shows receipts and does not infer permission to resume', async () => {
  const { user, dialog } = await open();
  for (const file of [created, tracked])
    await user.click(dialog.getByRole('checkbox', { name: file.path }));
  await user.click(dialog.getByRole('button', { name: '回退所选改动并继续' }));
  await dialog.findByText('已回退');
  expect(resume).not.toHaveBeenCalled();
  await user.click(dialog.getByRole('button', { name: '保留当前文件并继续' }));
  expect(resume).toHaveBeenCalledWith(request);
  expect(restore).toHaveBeenCalledTimes(1);
});

test('a refused revision requires a fresh preview with the selection cleared', async () => {
  restore.mockResolvedValueOnce({
    ok: false,
    error: { code: 'agent.change_stale', message: '文件已变化。' },
  });
  const { user, dialog } = await open();
  await user.click(dialog.getByRole('checkbox', { name: created.path }));
  await user.click(dialog.getByRole('button', { name: '回退所选改动并继续' }));
  await dialog.findByRole('alert');
  expect(resume).not.toHaveBeenCalled();
  await user.click(dialog.getByRole('button', { name: '刷新文件改动' }));
  const selected = await dialog.findByRole('checkbox', { name: created.path });
  expect((selected as HTMLInputElement).checked).toBe(false);
  expect(restore).toHaveBeenCalledTimes(1);
});

test.each([
  [
    'agent.store_failed',
    'agent.changes.scope: persistent state violates agent.continue_unsettled',
    '操作结果待核对',
  ],
  ['agent.request_rejected', 'checkpoint.stale', '预览后发生了变化'],
])('keeps the preview and explains a rejected restore from %s', async (code, message, reason) => {
  restore.mockResolvedValueOnce({ ok: false, error: { code, message } });
  const { user, dialog } = await open();
  await user.click(dialog.getByRole('checkbox', { name: tracked.path }));
  await user.click(dialog.getByRole('button', { name: '回退所选改动并继续' }));
  expect((await dialog.findByRole('alert')).textContent).toContain(reason);
  expect(dialog.getByLabelText('差异 ' + tracked.path)).toBeTruthy();
  expect(restore).toHaveBeenCalledOnce();
  expect(resume).not.toHaveBeenCalled();
});

test('an unknown result never replays a restore or resumes the task automatically', async () => {
  restore.mockResolvedValueOnce({ ok: false, error: { code: 'ipc.transport_lost' } });
  const { user, dialog } = await open();
  await user.click(dialog.getByRole('checkbox', { name: tracked.path }));
  await user.click(dialog.getByRole('button', { name: '回退所选改动并继续' }));
  await dialog.findByText(/结果还没有确认/u);
  expect(dialog.getByLabelText('差异 ' + tracked.path)).toBeTruthy();
  expect((dialog.getByRole('checkbox', { name: tracked.path }) as HTMLInputElement).disabled).toBe(
    true,
  );
  expect(dialog.queryByRole('button', { name: '回退所选改动并继续' })).toBeNull();
  await user.click(dialog.getByRole('button', { name: '刷新文件改动' }));
  expect(
    ((await dialog.findByRole('checkbox', { name: tracked.path })) as HTMLInputElement).checked,
  ).toBe(false);
  expect(restore).toHaveBeenCalledTimes(1);
  expect(resume).not.toHaveBeenCalled();
});

test.each([
  ['agent.continue_unsettled', '操作的结果待核对'],
  ['agent.continue_mode_changed', '模式已暂停或改变'],
  ['agent.continue_stale', '进度已更新'],
  ['agent.file_restore_in_progress', '文件回退'],
  ['agent.continue_budget_exhausted', '预算已用完'],
])('explains why Core refused a continuation for %s', async (code, expected) => {
  resume.mockResolvedValueOnce({ ok: false, error: { code } });
  controls();
  fireEvent.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  expect((await screen.findByRole('alert')).textContent).toContain(expected);
  expect(restore).not.toHaveBeenCalled();
});

test('without a checkpoint a user can still keep the current files and continue', async () => {
  inspect.mockResolvedValueOnce({
    ok: true,
    value: { revision: '0', entries: [], gaps: ['项目没有可用的 Git 记录。'] },
  });
  const { user, dialog } = await open();
  expect(await dialog.findByText('项目没有可用的 Git 记录。')).toBeTruthy();
  expect(dialog.queryByRole('button', { name: '回退所选改动并继续' })).toBeNull();
  await user.click(dialog.getByRole('button', { name: '保留当前文件并继续' }));
  expect(restore).not.toHaveBeenCalled();
  expect(resume).toHaveBeenCalledWith(request);
});

test('permits a bound recovery request but excludes mode stops, older and active turns', () => {
  const state = { state: 'recovery_required', reason: 'agent.transport_interrupted' } as const;
  const interrupted = { ...item, turn: { ...item.turn, state } };
  expect(continuable(interrupted, true, true)).toBe(true);
  expect(continuable(interrupted, false, true)).toBe(false);
  expect(continuable(interrupted, true, false)).toBe(false);
  expect(
    continuable(
      { ...interrupted, turn: { ...item.turn, state: { ...state, reason: 'agent.mode_paused' } } },
      true,
      true,
    ),
  ).toBe(false);
});

test('continuing an earlier request shows subsequent inputs and submits the timeline just reviewed', async () => {
  const user = userEvent.setup();
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      review: {
        later_turns: 1,
        confirmed_through: 'subsequent',
        later_inputs: ['更换第二项交付要求'],
        attempts: [
          {
            agent_run_id: 'run-1',
            turn_task_id: 'first',
            sent: 2,
            metered: 1,
            input_tokens: 510,
            cached_input_tokens: 200,
            output_tokens: 57,
            completed_operations: 1,
            uncertain_operations: 0,
          },
        ],
      },
    },
  });
  render(<ContinueButton item={item} onChanged={changed} earlier />);
  await user.click(screen.getByRole('button', { name: '继续' }));
  expect(await screen.findByText('更换第二项交付要求')).toBeTruthy();
  expect(resume).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '保留当前文件并继续' }));
  await waitFor(() =>
    expect(resume).toHaveBeenCalledWith({ ...request, confirmed_through: 'subsequent' }),
  );
  expect(restore).not.toHaveBeenCalled();
});
