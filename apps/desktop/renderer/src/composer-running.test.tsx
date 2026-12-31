import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { SessionModelSelectorProjection } from '@aura/contracts/generated';
import { record } from './speech/capture';
vi.mock('./speech/capture', () => ({ record: vi.fn() }));
import { ResizableComposer } from './ResizableComposer';
import { resetComposerDraftsForTests } from './agent-session/composer-drafts';

// While a task runs the composer has no row of lane buttons. With nothing
// typed the send button stops the task; with a message it queues it for the next turn, where the
// queue offers to append it at once. A Plan or Goal chip carries its own way back to normal.

const selector = {
  binding_revision: '1',
  selected_model_profile_id: 'model',
  models: [],
  endpoints: [],
  providers: [],
} as unknown as SessionModelSelectorProjection;
const submit = vi.fn();
const resume = vi.fn();
const start = vi.fn();
const stop = vi.fn();
// The task modes are built-in commands of Core's catalog.
const builtin = (name: string, title: string) => ({
  name,
  title,
  description: title,
  kind: 'immediate',
  source: 'builtin',
  plugin: null,
  argument_hint: null,
  template: null,
  enabled: true,
  issue: null,
  location: null,
  revision: null,
});
beforeEach(() => {
  localStorage.clear();
  resetComposerDraftsForTests();
  submit.mockReset().mockResolvedValue({ ok: true, value: {} });
  resume.mockReset().mockResolvedValue({ ok: true, value: {} });
  start.mockReset().mockResolvedValue({ ok: true, value: {} });
  stop.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        listCommands: vi.fn().mockResolvedValue({
          ok: true,
          value: { commands: [builtin('plan', 'Plan 模式'), builtin('goal', 'Goal 模式')] },
        }),
        listSkills: vi.fn().mockResolvedValue({
          ok: true,
          value: { revision: 1, skills: [], roots: [], issue: null },
        }),
        submitAgentMessage: submit,
        continueAgent: resume,
        startAgent: start,
      },
    },
  });
});
afterEach(cleanup);

function renderComposer(running: boolean, interrupted = false) {
  render(
    <ResizableComposer
      sessionId="session"
      lastTurn={
        interrupted
          ? ({
              turn: {
                session_id: 'session',
                turn_task_id: 'previous',
                root_user_event_id: 'original',
                revision: '3',
                mode: 'normal',
                state: { state: 'cancelled' },
              },
            } as import('@aura/contracts/generated').AgentTurnView)
          : undefined
      }
      activeTurn={running ? 'turn' : undefined}
      activeRunId={running ? 'run' : undefined}
      workspaceId="workspace"
      queuePending={false}
      onChanged={vi.fn()}
      onStop={stop}
      demoMode={false}
      modelSelector={selector}
      onOpenModelSettings={vi.fn()}
      onOpenPromptInspector={vi.fn()}
      onOpenSecuritySettings={vi.fn()}
      onOpenSettings={vi.fn()}
      onOpenPanel={vi.fn()}
      onSelectModel={vi.fn()}
      onSetPermissionMode={vi.fn()}
      permissionMode="read_only"
      promptInspector={undefined}
    />,
  );
  return screen.getByRole('textbox', { name: '输入消息' }) as HTMLTextAreaElement;
}

test('an interrupted turn can be continued once with an empty composer and draft takes priority', async () => {
  const box = renderComposer(false, true);
  fireEvent.change(box, { target: { value: '新任务' } });
  expect(screen.queryByRole('button', { name: '继续' })).toBeNull();
  fireEvent.change(box, { target: { value: '' } });
  fireEvent.click(screen.getByRole('button', { name: '继续' }));
  await waitFor(() =>
    expect(resume).toHaveBeenCalledExactlyOnceWith({
      session_id: 'session',
      turn_task_id: 'previous',
      root_user_event_id: 'original',
      expected_revision: '3',
    }),
  );
  expect(submit).not.toHaveBeenCalled();
});

test('the composer has a microphone without starting capture on mount', () => {
  renderComposer(false);
  expect(screen.getByRole('button', { name: '语音输入' })).toBeTruthy();
});

test('overflowing paste expands until a successful send, including a queued message', async () => {
  const area = renderComposer(true);
  const handle = screen.getByRole('separator', { name: '调整消息编辑器高度' });
  const height = () => handle.getAttribute('aria-valuenow');
  Object.defineProperties(area, {
    clientHeight: { get: () => Number(height()) },
    scrollHeight: { get: () => (area.value.length > 60 ? 400 : 30) },
  });
  const paste = (value: string) =>
    fireEvent.input(area, { inputType: 'insertFromPaste', data: value, target: { value } });
  paste('short');
  expect(height()).toBe('68');
  const text = '长文本'.repeat(100);
  paste(text);
  paste(text + '追加');
  expect(height()).toBe(handle.getAttribute('aria-valuemax'));
  submit.mockResolvedValueOnce({ ok: false, error: { message: 'agent.inbox_full' } });
  const send = screen.getByRole('button', { name: '加入下一轮队列' });
  await userEvent.click(send);
  await screen.findByText(/排队的消息太多/u);
  expect(height()).toBe(handle.getAttribute('aria-valuemax'));
  expect(area.value).toBe(text + '追加');
  await userEvent.click(send);
  await waitFor(() => expect(height()).toBe('68'));
  expect(area.value).toBe('');
});

test('typing and paste expand automatically, and manual resizing wins until send', async () => {
  const area = renderComposer(false);
  const handle = screen.getByRole('separator', { name: '调整消息编辑器高度' });
  Object.defineProperties(area, { clientHeight: { value: 68 }, scrollHeight: { value: 490 } });
  const paste = (value: string) =>
    fireEvent.input(area, { inputType: 'insertFromPaste', data: value, target: { value } });
  const text = '一行\n'.repeat(30);
  fireEvent.input(area, { inputType: 'insertText', target: { value: text } });
  expect(handle.getAttribute('aria-valuenow')).toBe('260');
  fireEvent.keyDown(handle, { key: 'ArrowDown' });
  paste(text + text + text);
  expect(handle.getAttribute('aria-valuenow')).toBe('248');
  await userEvent.click(screen.getByRole('button', { name: '发送消息' }));
  await waitFor(() => expect(area.value).toBe(''));
  expect(handle.getAttribute('aria-valuenow')).toBe('68');
  paste(text);
  expect(handle.getAttribute('aria-valuenow')).toBe('260');
});

// Where a turn operates programs is chosen on Settings → 高级功能, never in the composer.
test('with computer control on, the composer offers no desktop and its message names none', async () => {
  Object.assign(window.aura.v1, {
    computer: {
      settings: vi
        .fn()
        .mockResolvedValue({ ok: true, value: { revision: 1, settings: { enabled: true } } }),
    },
  });
  const user = userEvent.setup();
  const editor = renderComposer(true);
  await user.type(editor, '读取记事本');
  await user.click(screen.getByRole('button', { name: '加入下一轮队列' }));
  expect(submit).toHaveBeenCalledWith(
    expect.objectContaining({ destination: { lane: 'next_turn' } }),
  );
  expect(submit.mock.calls.at(-1)?.[0]).not.toHaveProperty('computer_mode');
  expect(screen.queryByRole('button', { name: /^电脑：/u })).toBeNull();
});

test('with a task running and nothing typed, the send button stops the task', async () => {
  const user = userEvent.setup();
  renderComposer(true);
  const composer = screen.getByRole('region', { name: '消息编辑器' });
  expect(composer.textContent).not.toContain('发送将进入下一轮');
  expect(within(composer).queryByRole('button', { name: '追加到当前任务' })).toBeNull();
  await user.click(within(composer).getByRole('button', { name: '停止当前任务' }));
  expect(stop).toHaveBeenCalledTimes(1);
  expect(submit).not.toHaveBeenCalled();
});

test('typing turns the stop button back into send, and the message joins the queue', async () => {
  const user = userEvent.setup();
  const box = renderComposer(true);
  await user.type(box, '再看看测试');
  const composer = screen.getByRole('region', { name: '消息编辑器' });
  expect(within(composer).queryByRole('button', { name: '停止当前任务' })).toBeNull();
  await user.click(within(composer).getByRole('button', { name: '加入下一轮队列' }));
  expect(submit).toHaveBeenCalledWith({
    session_id: 'session',
    text: '再看看测试',
    destination: { lane: 'next_turn' },
  });
  expect(stop).not.toHaveBeenCalled();
});

// /plan and /goal choose the mode; the + menu holds no modes; the chip's × leaves as before.
test('/plan chooses Plan; its chip has its own × that goes back to a normal conversation', async () => {
  const user = userEvent.setup();
  const box = renderComposer(false);
  await user.type(box, '/plan');
  await user.keyboard('{Enter}');
  expect(screen.getByText('Plan', { selector: '.composer-mode-chip *' })).toBeTruthy();
  expect((box as HTMLTextAreaElement).value).toBe('');
  await user.click(screen.getByRole('button', { name: '退出 Plan 模式' }));
  expect(screen.queryByText('Plan', { selector: '.composer-mode-chip *' })).toBeNull();
  await user.click(screen.getByRole('button', { name: '添加' }));
  expect(screen.queryByRole('menuitemradio')).toBeNull();
});

test('/goal chooses Goal, and its budgets open from its chip', async () => {
  const user = userEvent.setup();
  const box = renderComposer(false);
  await user.type(box, '/goal');
  await user.keyboard('{Enter}');
  await user.click(screen.getByRole('button', { name: 'Goal 预算' }));
  await user.type(screen.getByLabelText('Goal Token 预算'), '2000000');
  await user.type(screen.getByLabelText('Goal 模型步数预算'), '50');
  await user.type(box, '做一个小游戏');
  await user.click(screen.getByRole('button', { name: '发送消息' }));
  await vi.waitFor(() =>
    expect(start).toHaveBeenCalledWith(
      expect.objectContaining({
        text: '做一个小游戏',
        mode: 'goal',
        goal_budget: { max_tokens: 2000000, max_turns: 50 },
      }),
    ),
  );
});
test('Ctrl+Z of the expanding paste restores default height without sending and respects manual adjustment', () => {
  const input = renderComposer(false);
  const grip = screen.getByRole('separator', { name: '调整消息编辑器高度' });
  const height = () => Number(grip.getAttribute('aria-valuenow'));
  Object.defineProperties(input, {
    clientHeight: { get: height },
    scrollHeight: { get: () => (input.value.length > 32 ? 500 : 30) },
  });
  const apply = (inputType: string, value: string) =>
    fireEvent.input(input, { inputType, target: { value } });
  const big = '原有' + '段落'.repeat(140);
  apply('insertText', '原有');
  expect(height()).toBe(68);
  apply('insertFromPaste', big);
  expect(height()).toBe(260);
  apply('insertText', big + 'A');
  apply('historyUndo', big);
  expect(height()).toBe(260);
  apply('historyUndo', '原有');
  expect(height()).toBe(68);
  apply('historyRedo', big);
  expect(height()).toBe(260);
  fireEvent.keyDown(grip, { key: 'ArrowDown' });
  apply('historyUndo', '原有');
  expect(height()).toBe(248);
  expect(submit).not.toHaveBeenCalled();
});

test.each(['local', 'online'])(
  '%s streaming shows editable words and sends once after the pending tail',
  async (provider) => {
    const area = renderComposer(false);
    let finish!: (value: { ok: true; value: string }) => void;
    const pending = new Promise<{ ok: true; value: string }>((resolve) => {
      finish = resolve;
    });
    const speech = {
      prepare: vi.fn(async () => ({
        ok: true,
        value: {
          id: 'take',
          provider,
          clean: true,
          destination: provider === 'local' ? '' : 'voice.example',
        },
      })),
      cancel: vi.fn(),
      transcribe: vi
        .fn()
        .mockResolvedValueOnce({ ok: true, value: '测试句。' })
        .mockReturnValueOnce(pending),
    };
    Object.assign(window.aura.v1, { speech });
    let push!: (chunk: Int16Array) => void;
    const stop = vi.fn(async () => new Int16Array(4800).fill(3700));
    vi.mocked(record).mockImplementation(async (_signal, _done, onAudio) => {
      push = onAudio;
      return stop;
    });
    await userEvent.click(screen.getByRole('button', { name: '语音输入' }));
    await screen.findByRole('button', { name: '结束录音并转写' }, { timeout: 650 });
    expect(screen.queryByText('转为文字')).toBeNull();
    act(() => {
      for (let i = 0; i < 48; i++) push(new Int16Array(640).fill(i < 36 ? 3200 : 0));
    });
    await waitFor(() => expect(area.value).toBe('测试句。'));
    expect(document.querySelector('.speech-pending')).toBeTruthy();
    fireEvent.change(area, { target: { value: '更正句。' } });
    const send = screen.getByRole('button', { name: '发送消息' });
    fireEvent.click(send);
    fireEvent.click(send);
    await waitFor(() => expect(speech.transcribe).toHaveBeenCalledTimes(2));
    expect(stop).toHaveBeenCalledTimes(1);
    expect(submit).not.toHaveBeenCalled();
    await act(async () => finish({ ok: true, value: '尾音。' }));
    await waitFor(() =>
      expect(submit).toHaveBeenCalledWith(expect.objectContaining({ text: '更正句。尾音。' })),
    );
    expect(submit).toHaveBeenCalledTimes(1);
  },
);
