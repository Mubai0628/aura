import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { AgentTurnView } from '@aura/contracts/generated';
import { ContinueButton } from './TurnContinuation';

const refusal = {
  ok: false,
  error: { code: 'agent.store_failed', message: 'agent.continue.check: agent.continue_unsettled' },
};
const resume = vi.fn();
const refresh = vi.fn();

function turn(revision = '3') {
  return {
    turn: {
      session_id: 'session',
      turn_task_id: 'interrupted',
      root_user_event_id: 'source',
      revision,
      mode: 'normal',
      state: { state: 'recovery_required', reason: 'agent.core_restarted' },
    },
    assistant_messages: [],
  } as unknown as AgentTurnView;
}

function view(revision?: string) {
  const item = turn(revision);
  return (
    <>
      <ContinueButton item={item} onChanged={refresh} />
      <textarea aria-label="输入消息" />
      <ContinueButton item={item} onChanged={refresh} composer />
      <span>空白区</span>
    </>
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  resume.mockReset().mockResolvedValue(refusal);
  refresh.mockReset();
  vi.stubGlobal('aura', {
    v1: {
      continueAgent: resume,
      previewAgentChanges: vi.fn().mockResolvedValue({
        ok: true,
        value: { entries: [], gaps: [], revision: 'preview' },
      }),
    },
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const inline = () => screen.getAllByRole('button', { name: '继续' })[0]!;
const composer = () => screen.getAllByRole('button', { name: '继续' })[1]!;
const advance = (ms: number) =>
  act(() => {
    vi.advanceTimersByTime(ms);
  });
async function press(target: HTMLElement) {
  await act(async () => {
    fireEvent.pointerDown(target);
    target.focus();
    fireEvent.click(target);
  });
}

test('a refusal expires after six seconds and repeating the action starts a fresh interval', async () => {
  render(view());
  await press(composer());
  expect(screen.getByRole('alert').textContent).toContain('操作的结果待核对');
  advance(5_000);
  await press(composer());
  advance(1_000);
  expect(screen.getByRole('alert')).toBeTruthy();
  advance(5_000);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(resume).toHaveBeenCalledTimes(2);
  expect(refresh).toHaveBeenCalledTimes(2);
});

test('a pointer press on blank space, keyboard focus outside or window blur dismisses the notice', async () => {
  render(view());
  await press(composer());
  fireEvent.pointerDown(screen.getByText('空白区'));
  expect(screen.queryByRole('alert')).toBeNull();
  await press(composer());
  act(() => screen.getByRole('textbox').focus());
  expect(screen.queryByRole('alert')).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole('textbox'));
  await press(composer());
  fireEvent.blur(window);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(resume).toHaveBeenCalledTimes(3);
});

test('the two continue buttons never stack notices and Escape dismisses without another request', async () => {
  render(view());
  await press(inline());
  await press(composer());
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  expect(screen.getByRole('alert').closest('.agent-continue-composer')).toBeTruthy();
  fireEvent.keyDown(document, { key: 'Escape', isComposing: true });
  expect(screen.getByRole('alert')).toBeTruthy();
  fireEvent.keyDown(document, { key: 'Escape' });
  expect(screen.queryByRole('alert')).toBeNull();
  expect(resume).toHaveBeenCalledTimes(2);
});

test('a hovered notice stays readable and its close button is keyboard accessible', async () => {
  render(view());
  await press(composer());
  const message = screen.getByRole('alert');
  fireEvent.pointerEnter(message, { pointerType: 'mouse' });
  advance(10_000);
  expect(screen.getByRole('alert')).toBe(message);
  const close = within(message).getByRole('button', { name: '关闭提示' });
  act(() => close.focus());
  fireEvent.pointerLeave(message, { pointerType: 'mouse' });
  advance(10_000);
  expect(screen.getByRole('alert')).toBe(message);
  await press(close);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(document.activeElement).toBe(composer());
  expect(resume).toHaveBeenCalledOnce();
});

test('hover pauses only the current notice and leaving resumes expiry', async () => {
  render(view());
  await press(inline());
  const message = screen.getByRole('alert');
  fireEvent.pointerEnter(message, { pointerType: 'mouse' });
  advance(7_000);
  fireEvent.pointerLeave(message, { pointerType: 'mouse' });
  advance(6_000);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a pending refusal cannot cover the editor once the user moved on', async () => {
  let resolve!: (result: typeof refusal) => void;
  resume.mockReturnValueOnce(
    new Promise<typeof refusal>((done) => {
      resolve = done;
    }),
  );
  render(view());
  await press(composer());
  act(() => screen.getByRole('textbox').focus());
  await act(async () => resolve(refusal));
  expect(refresh).toHaveBeenCalledOnce();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole('textbox'));
});

test('a new revision drops the previous notice', async () => {
  const { rerender } = render(view());
  await press(composer());
  expect(screen.getByRole('alert')).toBeTruthy();
  rerender(view('4'));
  expect(screen.queryByRole('alert')).toBeNull();
  rerender(view());
  expect(screen.queryByRole('alert')).toBeNull();
});

test('dialog errors remain until handled, then do not reappear beneath the message', async () => {
  render(view());
  await press(screen.getByRole('button', { name: '查看改动' }));
  const dialog = within(screen.getByRole('dialog'));
  await press(dialog.getByRole('button', { name: '保留当前文件并继续' }));
  advance(15_000);
  expect(dialog.getByRole('alert').textContent).toContain('操作的结果待核对');
  await press(dialog.getByRole('button', { name: '关闭' }));
  expect(screen.queryByRole('alert')).toBeNull();
  expect(resume).toHaveBeenCalledOnce();
});
