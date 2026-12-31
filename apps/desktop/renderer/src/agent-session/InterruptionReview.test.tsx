import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { AgentTurnView } from '@aura/contracts/generated';
import { ContinueButton } from './TurnContinuation';

const resume = vi.fn();
const inspect = vi.fn();
const restore = vi.fn();
const changed = vi.fn();
const point = { session_id: 'here', turn_task_id: 'stopped' };
const request = { ...point, root_user_event_id: 'root', expected_revision: '3' };
const item = {
  turn: {
    ...point,
    root_user_event_id: 'root',
    revision: '3',
    mode: 'normal',
    state: { state: 'recovery_required', reason: 'agent.core_restarted' },
  },
} as unknown as AgentTurnView;

const revision = { algorithm: 'blake3', hex: 'a'.repeat(64) };
const script = 'node --check index.js';
const command = {
  tool_call_id: 'call',
  shell: 'powershell',
  process_id: 1080,
  process_state: 'ended',
  script,
};
const preview = {
  revision: 'snapshot',
  gaps: [],
  entries: [
    {
      path: 'index.js',
      kind: 'created',
      had_changes: false,
      can_restore: true,
      keeps_edits: false,
      diff: '-ok',
    },
  ],
  review: {
    confirmed_through: point.turn_task_id,
    later_turns: 0,
    later_inputs: [],
    attempts: [
      {
        agent_run_id: 'run',
        turn_task_id: point.turn_task_id,
        sent: 4,
        metered: 3,
        input_tokens: 12,
        output_tokens: 5,
        cached_input_tokens: 6,
        completed_operations: 3,
        uncertain_operations: 1,
      },
    ],
    interruption: { revision, commands: [command] },
  },
};
const refusal = (code: string) => ({
  ok: false,
  error: {
    code: 'agent.store_failed',
    message: 'agent.continue.check: persistent state violates ' + code,
  },
});
function setup(earlier = false) {
  render(
    <>
      <ContinueButton item={item} onChanged={changed} earlier={earlier} />
      <ContinueButton item={item} onChanged={changed} composer />
      <button type="button">另一个任务</button>
    </>,
  );
  return userEvent.setup();
}

beforeEach(() => {
  changed.mockReset();
  resume.mockReset().mockResolvedValue({ ok: true, value: {} });
  inspect.mockReset().mockResolvedValue({ ok: true, value: preview });
  restore.mockReset();
  vi.stubGlobal('aura', {
    v1: { continueAgent: resume, previewAgentChanges: inspect, restoreAgentChanges: restore },
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test.each([0, 1])(
  'reviewing an interrupted command from control %i needs a separate, bound confirmation',
  async (index) => {
    const user = setup();
    resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
    await user.click(screen.getAllByRole('button', { name: '继续' })[index]!);
    const dialog = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
    expect(await dialog.findByText(script)).toBeTruthy();
    expect(dialog.getByText('index.js')).toBeTruthy();
    expect(dialog.getByText(/进程已结束/u)).toBeTruthy();
    expect(dialog.getByText(/不会重跑/u)).toBeTruthy();
    expect(resume).toHaveBeenCalledExactlyOnceWith(request);
    expect(inspect).toHaveBeenCalledExactlyOnceWith(point);
    expect(screen.queryByRole('alert')).toBeNull();
    await user.dblClick(dialog.getByRole('button', { name: '按当前进度继续' }));
    expect(resume).toHaveBeenCalledTimes(2);
    expect(resume).toHaveBeenLastCalledWith({ ...request, reviewed_interruption: revision });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(restore).not.toHaveBeenCalled();
  },
);

test('cancelling a review never restores a file or starts a successor', async () => {
  const user = setup();
  resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
  await user.click(screen.getAllByRole('button', { name: '继续' })[1]!);
  await user.click(await screen.findByRole('button', { name: '取消' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(resume).toHaveBeenCalledExactlyOnceWith(request);
  expect(restore).not.toHaveBeenCalled();
});

test('the whole file row opens its own diff without scheduling a rollback or continuing', async () => {
  const user = setup();
  resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      entries: [
        ...preview.entries,
        { ...preview.entries[0], path: 'src/second.ts', diff: '-second' },
      ],
    },
  });
  await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  const review = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
  await user.click(await review.findByText('src/second.ts'));
  const files = within(screen.getByRole('dialog', { name: '查看改动' }));
  expect(files.getByLabelText('差异 src/second.ts').textContent).toContain('-second');
  expect(files.getByText('已选 0 项')).toBeTruthy();
  await user.click(files.getByRole('button', { name: '保留当前文件并继续' }));
  expect(restore).not.toHaveBeenCalled();
  expect(resume).toHaveBeenCalledTimes(2);
  expect(resume).toHaveBeenLastCalledWith({ ...request, reviewed_interruption: revision });
});

test('file review keeps the later inputs visible and passes the reviewed timeline boundary', async () => {
  const user = setup(true);
  inspect.mockResolvedValue({
    ok: true,
    value: {
      ...preview,
      review: {
        ...preview.review,
        confirmed_through: 'latest',
        later_turns: 1,
        later_inputs: ['保留测试数据'],
      },
    },
  });
  await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  const files = within(await screen.findByRole('dialog', { name: '查看改动' }));
  expect(files.getByText('保留测试数据')).toBeTruthy();
  expect(resume).not.toHaveBeenCalled();
  await user.click(files.getByRole('button', { name: '保留当前文件并继续' }));
  expect(resume).toHaveBeenCalledExactlyOnceWith({
    ...request,
    reviewed_interruption: revision,
    confirmed_through: 'latest',
  });
  expect(restore).not.toHaveBeenCalled();
});

test.each(['running', 'unverified'])(
  'a %s process cannot be acknowledged as stopped and exposes process tracing actions',
  async (process_state) => {
    const user = setup();
    const readShellExecution = vi.fn().mockResolvedValue({
      ok: true,
      value: {
        tool_call_id: 'call',
        state: 'running',
        command: {
          shell: 'powershell',
          script,
          working_directory: 'D:\\Dev\\Sample',
        },
        environment_version: 'v1',
        stdout: [],
        stderr: [],
        stdout_eof: false,
        stderr_eof: false,
        stdout_total_bytes: 0,
        stderr_total_bytes: 0,
      },
    });
    vi.stubGlobal('aura', {
      v1: {
        continueAgent: resume,
        previewAgentChanges: inspect,
        restoreAgentChanges: restore,
        readShellExecution,
      },
    });
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });
    resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
    inspect.mockResolvedValueOnce({
      ok: true,
      value: {
        ...preview,
        review: {
          ...preview.review,
          interruption: {
            commands: [
              {
                ...command,
                process_state,
                process_name: 'node.exe',
                operation_id: 'op_0123456789abcdef',
                working_dir: 'D:\\Dev\\Sample',
              },
            ],
          },
        },
      },
    });
    await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
    const dialog = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
    expect(await dialog.findByText(script)).toBeTruthy();
    expect(dialog.getByText('node.exe')).toBeTruthy();
    expect(dialog.getByText(/D:\\Dev\\Sample/u)).toBeTruthy();
    expect(
      dialog.getAllByText(process_state === 'running' ? /仍在运行/u : /无法确认进程/u).length,
    ).toBeGreaterThan(0);
    expect(dialog.queryByRole('button', { name: '按当前进度继续' })).toBeNull();
    await user.click(dialog.getByRole('button', { name: '复制终止命令' }));
    expect(writeText).toHaveBeenCalledWith('Stop-Process -Id 1080 -Force');
    await user.click(dialog.getByRole('button', { name: '查看执行输出' }));
    expect(readShellExecution).toHaveBeenCalled();
    const footer = within(
      screen.getByRole('dialog', { name: '查看运行中的操作' }).querySelector('footer')!,
    );
    await user.click(footer.getByRole('button', { name: '刷新状态' }));
    expect(await dialog.findByRole('button', { name: '按当前进度继续' })).toBeTruthy();
    expect(resume).toHaveBeenCalledTimes(1);
  },
);

test('stopping a running process polls silently in-place without flashing loading state', async () => {
  const user = setup();
  const stopProcess = vi.fn().mockResolvedValue({ ok: true, value: { stopped: true } });
  const runningPreview = {
    ...preview,
    review: {
      ...preview.review,
      interruption: {
        commands: [{ ...command, process_state: 'running', process_name: 'powershell.exe' }],
      },
    },
  };
  const endedPreview = {
    ...preview,
    review: {
      ...preview.review,
      interruption: {
        revision,
        commands: [{ ...command, process_state: 'ended', process_name: 'powershell.exe' }],
      },
    },
  };
  const delayedPoll = Promise.withResolvers<{ ok: true; value: typeof endedPreview }>();
  vi.stubGlobal('aura', {
    v1: {
      continueAgent: resume,
      previewAgentChanges: inspect,
      restoreAgentChanges: restore,
      terminal: { stopProcess },
    },
  });
  resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
  inspect.mockResolvedValueOnce({ ok: true, value: runningPreview });
  inspect.mockReturnValueOnce(delayedPoll.promise);

  await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  const dialog = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
  expect(await dialog.findByText('powershell.exe')).toBeTruthy();

  await user.click(dialog.getByRole('button', { name: '停止进程' }));
  expect(stopProcess).toHaveBeenCalledWith({ session_id: 'here', tool_call_id: 'call' });
  expect(dialog.queryByText('正在读取进程和操作状态…')).toBeNull();
  expect(dialog.getByText('powershell.exe')).toBeTruthy();

  await act(async () => delayedPoll.resolve({ ok: true, value: endedPreview }));
  expect(await dialog.findByText(/进程已结束/u)).toBeTruthy();
  expect(dialog.getByRole('button', { name: '按当前进度继续' })).toBeTruthy();
});

test('3-second auto-poll updates status in-place without flashing loading state', async () => {
  vi.useFakeTimers();
  try {
    const runningPreview = {
      ...preview,
      review: {
        ...preview.review,
        interruption: {
          commands: [{ ...command, process_state: 'running', process_name: 'node.exe' }],
        },
      },
    };
    const clearedPreview = {
      ...preview,
      review: { ...preview.review, interruption: undefined },
    };
    resume.mockResolvedValueOnce(refusal('agent.continue_review_required'));
    inspect.mockResolvedValueOnce({ ok: true, value: runningPreview });
    inspect.mockResolvedValueOnce({ ok: true, value: clearedPreview });

    render(<ContinueButton item={item} onChanged={changed} />);
    await act(async () => {
      screen.getByRole('button', { name: '继续' }).click();
    });
    const dialog = within(screen.getByRole('dialog', { name: '查看运行中的操作' }));
    expect(dialog.getByText('node.exe')).toBeTruthy();
    expect(dialog.queryByText('正在读取进程和操作状态…')).toBeNull();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(inspect).toHaveBeenCalledTimes(2);
    expect(dialog.queryByText('正在读取进程和操作状态…')).toBeNull();
    expect(dialog.getByText(/均已结束，可以按当前进度继续/u)).toBeTruthy();
    expect(dialog.getByRole('button', { name: '按当前进度继续' })).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});

test('a live database operation opens the running-operations dialog and lists operation details', async () => {
  const user = setup();
  resume.mockResolvedValueOnce(refusal('agent.continue_live_operation'));
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      review: {
        ...preview.review,
        interruption: {
          commands: [],
          active_operations: [
            {
              operation_id: 'op_live_1234567890',
              tool_call_id: 'call_live',
              kind: 'fs.delete',
              state: 'running',
              summary: 'boss-turned-around-evidence/basic-detail',
            },
          ],
        },
      },
    },
  });
  await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  const dialog = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
  expect(await dialog.findByText('正在进行的操作')).toBeTruthy();
  expect(dialog.getByText('fs.delete')).toBeTruthy();
  expect(dialog.getByText('boss-turned-around-evidence/basic-detail')).toBeTruthy();
  expect(dialog.queryByRole('button', { name: '按当前进度继续' })).toBeNull();
});

test('a stale file or receipt requires a fresh review and never reuses the old proof', async () => {
  const user = setup();
  resume
    .mockResolvedValueOnce(refusal('agent.continue_review_required'))
    .mockResolvedValueOnce(refusal('agent.continue_review_changed'));
  await user.click(screen.getAllByRole('button', { name: '继续' })[0]!);
  const dialog = within(await screen.findByRole('dialog', { name: '查看运行中的操作' }));
  await user.click(await dialog.findByRole('button', { name: '按当前进度继续' }));
  expect((await dialog.findByRole('alert')).textContent).toContain('刷新');
  expect(dialog.queryByRole('button', { name: '按当前进度继续' })).toBeNull();
  const fresh = { ...revision, hex: 'f'.repeat(64) };
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      review: { ...preview.review, interruption: { revision: fresh, commands: [command] } },
    },
  });
  await user.click(dialog.getByRole('button', { name: '刷新状态' }));
  await user.click(await dialog.findByRole('button', { name: '按当前进度继续' }));
  expect(resume).toHaveBeenLastCalledWith({ ...request, reviewed_interruption: fresh });
});

test('a late refusal cannot open a review after focus moved elsewhere', async () => {
  const user = setup();
  const delayed = Promise.withResolvers<ReturnType<typeof refusal>>();
  resume.mockReturnValueOnce(delayed.promise);
  await user.click(screen.getAllByRole('button', { name: '继续' })[1]!);
  await user.click(screen.getByRole('button', { name: '另一个任务' }));
  await act(async () => delayed.resolve(refusal('agent.continue_review_required')));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(inspect).not.toHaveBeenCalled();
});

test('a previously reviewed command does not block a later attempt with no new unsettled operations', async () => {
  const user = setup();
  const [original] = preview.review.attempts;
  inspect.mockResolvedValueOnce({
    ok: true,
    value: {
      ...preview,
      review: {
        ...preview.review,
        interruption: undefined,
        attempts: [
          { ...original, turn_task_id: 'earlier' },
          { ...original, agent_run_id: 'resumed', uncertain_operations: 0 },
        ],
      },
    },
  });
  await user.click(screen.getByRole('button', { name: '查看改动' }));
  await user.click(await screen.findByRole('button', { name: '保留当前文件并继续' }));
  expect(resume).toHaveBeenCalledExactlyOnceWith(request);
});
