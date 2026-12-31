import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import {
  clearSessionViewportMemory,
  setSessionFollowing,
  writeSessionViewportMemory,
} from './session-viewport-memory';
import { MAX_MOUNTED_TURNS, prefetchAgentSession, useAgentSession } from './useAgentSession';

const read = vi.fn();
// Projection subsets exercise the consumer; Rust/bridge tests own DTO shape.
const page = (
  session: string,
  revision: string,
  ids: number[],
  runtime = 'runtime-a',
  before?: string,
) => ({
  ok: true,
  value: {
    session_id: session,
    revision,
    runtime_instance_id: runtime,
    active: null,
    inbox: { messages: [] },
    next_before_turn_task_id: null,
    turns: [
      {
        turn: { turn_task_id: 'turn' },
        user_messages: ids.map((n) => ({ event_id: `user-${n}`, text: `${n}` })),
        assistant_messages: [],
        next_messages: before
          ? { turn_task_id: 'turn', before_user_event_id: before, before_model_step_id: null }
          : null,
      },
    ],
  },
});
beforeEach(() => {
  vi.useFakeTimers();
  read.mockReset();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { readAgentHistory: read } },
  });
});
afterEach(() => {
  cleanup();
  clearSessionViewportMemory();
  vi.useRealTimers();
});

test('polling preserves explicitly loaded older messages without duplicate or lost sources', async () => {
  read.mockResolvedValueOnce(page('history-pages', '1', [3, 4], 'runtime-a', 'user-3'));
  const { result } = renderHook(() => useAgentSession('history-pages'));
  await act(async () => undefined);
  read.mockResolvedValueOnce(page('history-pages', '1', [1, 2]));
  await act(() => result.current.loadTurnOlder('turn'));
  expect(result.current.projection?.turns[0]?.user_messages.map((v) => v.event_id)).toEqual([
    'user-1',
    'user-2',
    'user-3',
    'user-4',
  ]);
  read.mockResolvedValueOnce(page('history-pages', '2', [4, 5], 'runtime-a', 'user-4'));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.turns[0]?.user_messages.map((v) => v.event_id)).toEqual([
    'user-1',
    'user-2',
    'user-3',
    'user-4',
    'user-5',
  ]);
  expect(result.current.projection?.turns[0]?.next_messages).toBeNull();
});

test('a delayed response from the previous session cannot replace the selected session', async () => {
  let release: (value: unknown) => void = () => undefined;
  read.mockReturnValueOnce(
    new Promise((done) => {
      release = done;
    }),
  );
  const { result, rerender } = renderHook(({ session }) => useAgentSession(session), {
    initialProps: { session: 'late-a' },
  });
  read.mockResolvedValueOnce(page('late-b', '2', [2]));
  rerender({ session: 'late-b' });
  await act(async () => undefined);
  await act(async () => {
    release(page('late-a', '999', [1]));
  });
  expect(result.current.projection?.session_id).toBe('late-b');
  expect(result.current.projection?.turns[0]?.user_messages[0]?.event_id).toBe('user-2');
});

test('a fresh Core runtime replaces the old revision and partial history', async () => {
  read.mockResolvedValueOnce(page('runtime-change', '100', [1]));
  const { result } = renderHook(() => useAgentSession('runtime-change'));
  await act(async () => undefined);
  read.mockResolvedValueOnce(page('runtime-change', '2', [2], 'runtime-b'));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.runtime_instance_id).toBe('runtime-b');
  expect(result.current.projection?.turns[0]?.user_messages.map((v) => v.event_id)).toEqual([
    'user-2',
  ]);
});

/** The automatic pager decides whether to keep reading from the answer of one
 *  page, so the three outcomes have to be distinguishable. */
test('a page of earlier turns reports whether it really moved the history', async () => {
  const withCursor = (before: string | null, ids: number[]) => ({
    ...page('older-turns', '5', ids),
    value: { ...page('older-turns', '5', ids).value, next_before_turn_task_id: before },
  });
  read.mockResolvedValueOnce(withCursor('turn-1', [1]));
  const { result } = renderHook(() => useAgentSession('older-turns'));
  await act(async () => undefined);

  // A page that arrives and moves the cursor forward: keep reading.
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'older-turns',
      revision: '6',
      runtime_instance_id: 'runtime-a',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 'turn-0',
      turns: [
        { turn: { turn_task_id: 'turn-0' }, user_messages: [], assistant_messages: [] },
        ...withCursor(null, [1]).value.turns,
      ],
    },
  });
  await expect(result.current.loadOlder()).resolves.toBe(true);

  // The same cursor answered again with what is already on screen: stop.
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'older-turns',
      revision: '6',
      runtime_instance_id: 'runtime-a',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 'turn-0',
      turns: withCursor(null, [1]).value.turns,
    },
  });
  await expect(result.current.loadOlder()).resolves.toBe(false);

  // A failed read is reported as "nothing arrived" rather than as success.
  read.mockResolvedValueOnce({ ok: false, error: { message: '读取失败' } });
  await expect(result.current.loadOlder()).resolves.toBe(false);

  // A turn with no older cursor left is not a request at all.
  await expect(result.current.loadTurnOlder('missing-turn')).resolves.toBeUndefined();
});

// What a running step writes into a tool call is not stored, so it does not
// move the revision; a poll that brings new figures for it still shows them.
test('a running step’s tool input is taken from a poll of the same revision', async () => {
  const running = (bytes: number) => {
    const value = page('live-input', '7', [1]);
    value.value.active = { agent_run_id: 'run' } as never;
    value.value.turns[0]!.assistant_messages = [
      {
        model_step_id: 'step',
        partial: true,
        text: '',
        tool_input: [{ title: '写入文件', received_bytes: bytes, complete: false }],
      },
    ] as never;
    return value;
  };
  read.mockResolvedValueOnce(running(1024));
  const { result } = renderHook(() => useAgentSession('live-input'));
  await act(async () => undefined);
  const shown = () =>
    (result.current.projection?.turns[0]?.assistant_messages[0] as { tool_input?: unknown[] })
      ?.tool_input;
  expect(shown()).toEqual([{ title: '写入文件', received_bytes: 1024, complete: false }]);
  read.mockResolvedValueOnce(running(18_637));
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(shown()).toEqual([{ title: '写入文件', received_bytes: 18_637, complete: false }]);
});

test('a poll can show an unsettled failure without changing the stored revision', async () => {
  const running = (diagnostic: string | null) => {
    const response = page('settlement-poll', '7', [1]);
    response.value.active = { agent_run_id: 'run' } as never;
    return {
      ...response,
      value: {
        ...response.value,
        turns: response.value.turns.map((turn) => ({ ...turn, diagnostic })),
      },
    };
  };
  read.mockResolvedValueOnce(running(null));
  const { result } = renderHook(() => useAgentSession('settlement-poll'));
  await act(async () => undefined);
  expect(result.current.projection?.turns[0]?.diagnostic).toBeNull();

  read.mockResolvedValueOnce(running('agent.failure_settlement_pending'));
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(result.current.projection?.turns[0]?.diagnostic).toBe('agent.failure_settlement_pending');
  expect(result.current.projection?.revision).toBe('7');

  read.mockResolvedValueOnce(running(null));
  await act(() => vi.advanceTimersByTimeAsync(250));
  expect(result.current.projection?.turns[0]?.diagnostic).toBeNull();
});

// Coming back to a
// conversation the window has already read shows it at once; the read refreshes it quietly.
test('coming back to a conversation already read shows it at once, not "loading"', async () => {
  read.mockResolvedValue(page('come-back', '1', [1]));
  const first = renderHook(() => useAgentSession('come-back'));
  await act(async () => undefined);
  expect(first.result.current.loading).toBe(false);
  first.unmount();
  read.mockReturnValue(new Promise(() => undefined));
  const again = renderHook(() => useAgentSession('come-back'));
  expect(again.result.current.loading).toBe(false);
  expect(again.result.current.projection?.turns[0]?.user_messages[0]?.event_id).toBe('user-1');
});

// A
// conversation opens with its newest turns; earlier ones come in small pages as the top nears, and
// the polls that follow the running turn read only the newest.
test('a conversation opens with its newest turns; earlier ones and the polls come in small reads', async () => {
  read.mockResolvedValue({
    ...page('fast-open', '1', [9]),
    value: { ...page('fast-open', '1', [9]).value, next_before_turn_task_id: 'turn-earlier' },
  });
  const { result } = renderHook(() => useAgentSession('fast-open'));
  await act(async () => undefined);
  expect(read.mock.calls[0]?.[0]).toMatchObject({ session_id: 'fast-open', limit: 2 });
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(read.mock.calls.at(-1)?.[0]).toMatchObject({ before_turn_task_id: null, limit: 2 });
  await act(() => result.current.loadOlder());
  expect(read.mock.calls.at(-1)?.[0]).toMatchObject({
    before_turn_task_id: 'turn-earlier',
    limit: 5,
  });
});

// Read ahead from the navigation, a conversation opens drawn.
test('a conversation read ahead opens at once, without "loading"', async () => {
  read.mockResolvedValue(page('read-ahead', '1', [1]));
  prefetchAgentSession('read-ahead');
  prefetchAgentSession('read-ahead');
  await act(async () => undefined);
  expect(read).toHaveBeenCalledTimes(1);
  expect(read.mock.calls[0]?.[0]).toMatchObject({ session_id: 'read-ahead', limit: 2 });
  const { result } = renderHook(() => useAgentSession('read-ahead'));
  expect(result.current.loading).toBe(false);
  expect(result.current.projection?.session_id).toBe('read-ahead');
});

test('earlier messages that were not read say so, why, and that what is shown stays', async () => {
  read.mockResolvedValueOnce(page('older-unread', '1', [3, 4], 'runtime-a', 'user-3'));
  const { result } = renderHook(() => useAgentSession('older-unread'));
  await act(async () => undefined);
  read.mockResolvedValueOnce({
    ok: false,
    error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
  });
  await act(() => result.current.loadTurnOlder('turn'));
  expect(result.current.error).toBe(
    '更早的消息没有读到（Aura Core 没有及时回复），已显示的内容不受影响；再向上滚动会重新读取。',
  );
  read.mockRejectedValueOnce(new Error('boom'));
  await act(() => result.current.loadTurnOlder('turn'));
  expect(result.current.error).toBe(
    '更早的消息没有读到，已显示的内容不受影响；再向上滚动会重新读取。',
  );
  expect(result.current.projection?.turns[0]?.user_messages).toHaveLength(2);
});

test('a conversation that could not be read says it is tried again and what to do if it stays', async () => {
  read.mockRejectedValueOnce(new Error('Aura Core pipe disconnected'));
  const { result } = renderHook(() => useAgentSession('unread-session'));
  await act(async () => undefined);
  expect(result.current.error).toBe(
    '暂时读不到这个会话（与 Aura Core 的连接断开了），会自动重试；一直这样请重启 Aura。',
  );
});

test('loadOlder invokes beforeCommit synchronously before updating projection', async () => {
  const withCursor = (before: string | null, ids: number[]) => ({
    ...page('before-commit', '1', ids),
    value: { ...page('before-commit', '1', ids).value, next_before_turn_task_id: before },
  });
  read.mockResolvedValueOnce(withCursor('turn-0', [2]));
  const { result } = renderHook(() => useAgentSession('before-commit'));
  await act(async () => undefined);
  let sawOldLength = false;
  const beforeCommit = vi.fn(() => {
    sawOldLength = result.current.projection?.turns.length === 1;
  });
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'before-commit',
      revision: '1',
      runtime_instance_id: 'runtime-a',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: [
        { turn: { turn_task_id: 'turn-0' }, user_messages: [], assistant_messages: [] },
        ...withCursor(null, [2]).value.turns,
      ],
    },
  });
  await act(() => result.current.loadOlder(beforeCommit));
  expect(beforeCommit).toHaveBeenCalledTimes(1);
  expect(sawOldLength).toBe(true);
  expect(result.current.projection?.turns).toHaveLength(2);
});

test('polling merges and clears model_retrying while revision is unchanged', async () => {
  read.mockResolvedValueOnce(page('retry-live', '7', [1]));
  const { result } = renderHook(() => useAgentSession('retry-live'));
  await act(async () => undefined);
  expect(result.current.projection?.turns[0]?.model_retrying).toBeUndefined();

  const retrying = {
    phase: 'waiting',
    attempt: 2,
    max_attempts: 5,
    reason: '连接模型服务波动',
    since: '2026-12-23T10:00:00Z',
    wait_until: '2026-12-23T10:00:02Z',
  };
  const withRetry = page('retry-live', '7', [1]);
  read.mockResolvedValueOnce({
    ...withRetry,
    value: {
      ...withRetry.value,
      turns: [{ ...withRetry.value.turns[0]!, model_retrying: retrying }],
    },
  });
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.turns[0]?.model_retrying).toEqual(retrying);

  read.mockResolvedValueOnce(page('retry-live', '7', [1]));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.turns[0]?.model_retrying).toBeUndefined();
});

test('windowed switch-back mounts a compact slice around the anchored turn and supports loadNewer / jumpToLatest', async () => {
  const makeTurn = (idx: number) => ({
    turn: { turn_task_id: `t-${idx}` },
    user_messages: [{ event_id: `u-${idx}`, text: `msg ${idx}` }],
    assistant_messages: [],
    next_messages: null,
  });
  // First load returns 2 tail turns with a cursor; loadOlder fetches 22 older turns (total 24).
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'windowed-ses',
      revision: '1',
      runtime_instance_id: 'runtime-w',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 't-22',
      turns: [makeTurn(22), makeTurn(23)],
    },
  });
  const first = renderHook(() => useAgentSession('windowed-ses'));
  await act(async () => undefined);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'windowed-ses',
      revision: '1',
      runtime_instance_id: 'runtime-w',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: Array.from({ length: 22 }, (_, i) => makeTurn(i)),
    },
  });
  await act(() => first.result.current.loadOlder());
  expect(first.result.current.totalTurnsCount).toBe(24);
  first.unmount();

  // Record that the reader left at t-8 within the same runtime.
  writeSessionViewportMemory('windowed-ses', {
    runtimeInstanceId: 'runtime-w',
    following: false,
    anchorTurnId: 't-8',
    anchorViewportOffset: 10,
    scrollTop: 500,
  });
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'windowed-ses',
      revision: '1',
      runtime_instance_id: 'runtime-w',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 't-22',
      turns: [makeTurn(22), makeTurn(23)],
    },
  });
  const second = renderHook(() => useAgentSession('windowed-ses'));
  // Synchronous slice centered around t-8: [4..14] (11 turns out of 24).
  expect(second.result.current.projection?.turns.map((t) => t.turn.turn_task_id)).toEqual([
    't-4',
    't-5',
    't-6',
    't-7',
    't-8',
    't-9',
    't-10',
    't-11',
    't-12',
    't-13',
    't-14',
  ]);
  expect(second.result.current.windowStart).toBe(4);
  expect(second.result.current.hasNewerTurns).toBe(true);
  expect(second.result.current.projection?.next_before_turn_task_id).toBe('cached:t-4');

  // loadOlder reveals cached turns without hitting Core.
  const callsBefore = read.mock.calls.length;
  await act(() => second.result.current.loadOlder());
  expect(read.mock.calls.length).toBe(callsBefore);
  expect(second.result.current.windowStart).toBe(0);

  // loadNewer reveals 5 more cached turns toward the tail.
  await act(() => second.result.current.loadNewer());
  expect(second.result.current.projection?.turns.at(-1)?.turn.turn_task_id).toBe('t-19');
  expect(second.result.current.hasNewerTurns).toBe(true);

  // jumpToLatest snaps window back to the last 6 turns.
  act(() => second.result.current.jumpToLatest());
  expect(second.result.current.projection?.turns.map((t) => t.turn.turn_task_id)).toEqual([
    't-18',
    't-19',
    't-20',
    't-21',
    't-22',
    't-23',
  ]);
  expect(second.result.current.hasNewerTurns).toBe(false);
});

test('branch cursor recovers when background copy advances or finishes after returning null', async () => {
  const makeImported = (idx: number) => ({
    turn: { turn_task_id: `imp-${idx}` },
    user_messages: [{ event_id: `u-${idx}`, text: `msg ${idx}` }],
    assistant_messages: [],
    next_messages: null,
    imported: true,
  });
  const basePage = (
    revision: string,
    turns: ReturnType<typeof makeImported>[],
    nextBefore: string | null,
    copying: { copied_turns: number; total_turns: number; failed: boolean } | null,
  ) => ({
    ok: true,
    value: {
      session_id: 'branch-recover',
      revision,
      runtime_instance_id: 'runtime-b',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: nextBefore,
      branch_copying: copying,
      turns,
    },
  });

  // Initial open sees newest 2 turns with 6 copied out of 12.
  read.mockResolvedValueOnce(
    basePage('10', [makeImported(11), makeImported(12)], 'imp-11', {
      copied_turns: 6,
      total_turns: 12,
      failed: false,
    }),
  );
  const { result } = renderHook(() => useAgentSession('branch-recover'));
  await act(async () => undefined);

  // User scrolls up and overtakes the background copy: Core returns null at imp-7.
  read.mockResolvedValueOnce(
    basePage('10', [makeImported(7), makeImported(8), makeImported(9), makeImported(10)], null, {
      copied_turns: 6,
      total_turns: 12,
      failed: false,
    }),
  );
  await act(() => result.current.loadOlder());
  expect(result.current.projection?.next_before_turn_task_id).toBeNull();

  // Next poll has the same revision, but background copy progressed to 10/12.
  read.mockResolvedValueOnce(
    basePage('10', [makeImported(11), makeImported(12)], 'imp-11', {
      copied_turns: 10,
      total_turns: 12,
      failed: false,
    }),
  );
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.next_before_turn_task_id).toBe('imp-7');

  // Copy finishes (branch_copying -> null) at a higher revision; cursor stays recoverable.
  read.mockResolvedValueOnce(basePage('11', [makeImported(11), makeImported(12)], 'imp-11', null));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.branch_copying).toBeNull();
  expect(result.current.projection?.next_before_turn_task_id).toBe('imp-7');

  // User can now load all remaining older turns up to imp-1.
  read.mockResolvedValueOnce(
    basePage(
      '11',
      [
        makeImported(1),
        makeImported(2),
        makeImported(3),
        makeImported(4),
        makeImported(5),
        makeImported(6),
      ],
      null,
      null,
    ),
  );
  let moved: boolean | undefined;
  await act(async () => {
    moved = await result.current.loadOlder();
  });
  expect(moved).toBe(true);
  expect(result.current.projection?.turns[0]?.turn.turn_task_id).toBe('imp-1');
  expect(result.current.projection?.next_before_turn_task_id).toBeNull();
});

test('branch cursor recovers when revision jumps straight from copying to finished', async () => {
  const makeImported = (idx: number) => ({
    turn: { turn_task_id: `jump-${idx}` },
    user_messages: [{ event_id: `ju-${idx}`, text: `msg ${idx}` }],
    assistant_messages: [],
    next_messages: null,
    imported: true,
  });
  const basePage = (
    revision: string,
    turns: ReturnType<typeof makeImported>[],
    nextBefore: string | null,
    copying: { copied_turns: number; total_turns: number; failed: boolean } | null,
  ) => ({
    ok: true,
    value: {
      session_id: 'branch-jump',
      revision,
      runtime_instance_id: 'runtime-j',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: nextBefore,
      branch_copying: copying,
      turns,
    },
  });

  read.mockResolvedValueOnce(
    basePage('1', [makeImported(11), makeImported(12)], 'jump-11', {
      copied_turns: 6,
      total_turns: 12,
      failed: false,
    }),
  );
  const { result } = renderHook(() => useAgentSession('branch-jump'));
  await act(async () => undefined);

  read.mockResolvedValueOnce(
    basePage('1', [makeImported(7), makeImported(8), makeImported(9), makeImported(10)], null, {
      copied_turns: 6,
      total_turns: 12,
      failed: false,
    }),
  );
  await act(() => result.current.loadOlder());
  expect(result.current.projection?.next_before_turn_task_id).toBeNull();

  // Revision bumps directly as copying finishes (skipping any intermediate copied_turns poll).
  read.mockResolvedValueOnce(basePage('2', [makeImported(11), makeImported(12)], 'jump-11', null));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(result.current.projection?.branch_copying).toBeNull();
  expect(result.current.projection?.next_before_turn_task_id).toBe('jump-7');
});

test('continuous loadOlder caps mounted turns at MAX_MOUNTED_TURNS while preserving latestTurn and anchored loadNewer', async () => {
  const makeTurn = (idx: number) => ({
    turn: { turn_task_id: `cap-${idx}` },
    user_messages: [{ event_id: `u-${idx}`, text: `msg ${idx}` }],
    assistant_messages: [],
    next_messages: null,
  });
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'capped-ses',
      revision: '1',
      runtime_instance_id: 'runtime-c',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 'cap-24',
      turns: [makeTurn(24), makeTurn(25)],
    },
  });
  const { result } = renderHook(() => useAgentSession('capped-ses'));
  await act(async () => undefined);

  // Pull 4 pages of 5 turns (22 turns total in memory).
  for (const [from, to, nextBefore] of [
    [19, 24, 'cap-19'],
    [14, 19, 'cap-14'],
    [9, 14, 'cap-9'],
    [4, 9, null],
  ] as const) {
    read.mockResolvedValueOnce({
      ok: true,
      value: {
        session_id: 'capped-ses',
        revision: '1',
        runtime_instance_id: 'runtime-c',
        active: null,
        inbox: { messages: [] },
        next_before_turn_task_id: nextBefore,
        turns: Array.from({ length: to - from }, (_, i) => makeTurn(from + i)),
      },
    });
    await act(() => result.current.loadOlder());
  }

  expect(result.current.totalTurnsCount).toBe(22);
  expect(result.current.projection?.turns.length).toBeLessThanOrEqual(MAX_MOUNTED_TURNS);
  expect(result.current.hasNewerTurns).toBe(true);
  expect(result.current.latestTurn?.turn.turn_task_id).toBe('cap-25');

  let sawOlderStart = false;
  const beforeCommit = vi.fn(() => {
    sawOlderStart = result.current.windowStart === 0;
  });
  await act(() => result.current.loadNewer(beforeCommit));
  expect(beforeCommit).toHaveBeenCalledTimes(1);
  expect(sawOlderStart).toBe(true);
  expect(result.current.projection?.turns.length).toBeLessThanOrEqual(MAX_MOUNTED_TURNS);
  expect(result.current.windowStart).toBeGreaterThan(0);
});

test('live polling caps mounted window when following bottom and caps end when scrolled away', async () => {
  const makeTurn = (idx: number) => ({
    turn: { turn_task_id: `live-${idx}` },
    user_messages: [{ event_id: `lu-${idx}`, text: `msg ${idx}` }],
    assistant_messages: [],
    next_messages: null,
  });

  // 1) Following bottom: accumulating > MAX_MOUNTED_TURNS trims from the top.
  setSessionFollowing('live-follow', true);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'live-follow',
      revision: '1',
      runtime_instance_id: 'runtime-lf',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: [makeTurn(0), makeTurn(1)],
    },
  });
  const following = renderHook(() => useAgentSession('live-follow'));
  await act(async () => undefined);
  for (let i = 2; i < MAX_MOUNTED_TURNS + 4; i += 1) {
    read.mockResolvedValueOnce({
      ok: true,
      value: {
        session_id: 'live-follow',
        revision: String(i),
        runtime_instance_id: 'runtime-lf',
        active: null,
        inbox: { messages: [] },
        next_before_turn_task_id: null,
        turns: [makeTurn(i - 1), makeTurn(i)],
      },
    });
    await act(() => vi.advanceTimersByTimeAsync(1000));
  }
  expect(following.result.current.totalTurnsCount).toBe(MAX_MOUNTED_TURNS + 4);
  expect(following.result.current.projection?.turns.length).toBe(MAX_MOUNTED_TURNS);
  expect(following.result.current.windowStart).toBe(4);
  following.unmount();

  // 2) Scrolled away at a full 16-turn window: new turns never move windowStart; end caps at start + MAX_MOUNTED_TURNS.
  setSessionFollowing('live-away', true);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'live-away',
      revision: '1',
      runtime_instance_id: 'runtime-la',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: `live-${MAX_MOUNTED_TURNS - 2}`,
      turns: [makeTurn(MAX_MOUNTED_TURNS - 2), makeTurn(MAX_MOUNTED_TURNS - 1)],
    },
  });
  const away = renderHook(() => useAgentSession('live-away'));
  await act(async () => undefined);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'live-away',
      revision: '1',
      runtime_instance_id: 'runtime-la',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: Array.from({ length: MAX_MOUNTED_TURNS - 2 }, (_, i) => makeTurn(i)),
    },
  });
  await act(() => away.result.current.loadOlder());
  expect(away.result.current.windowStart).toBe(0);
  expect(away.result.current.projection?.turns.length).toBe(MAX_MOUNTED_TURNS);
  setSessionFollowing('live-away', false);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'live-away',
      revision: '2',
      runtime_instance_id: 'runtime-la',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: [
        makeTurn(MAX_MOUNTED_TURNS - 1),
        makeTurn(MAX_MOUNTED_TURNS),
        makeTurn(MAX_MOUNTED_TURNS + 1),
      ],
    },
  });
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(away.result.current.windowStart).toBe(0);
  expect(away.result.current.projection?.turns.length).toBe(MAX_MOUNTED_TURNS);
  expect(away.result.current.hasNewerTurns).toBe(true);
  expect(away.result.current.latestTurn?.turn.turn_task_id).toBe(`live-${MAX_MOUNTED_TURNS + 1}`);
});

test('concurrent loadOlder and loadNewer serialize without clobbering window bounds', async () => {
  const makeTruncatedTurn = (idx: number) => ({
    turn: { turn_task_id: `ser-${idx}`, state: { state: 'completed', final_report: '' } },
    user_messages: [
      {
        event_id: `su-${idx}`,
        text: `preview ${idx}`,
        total_bytes: 2048,
        sealed_revision: `rev-${idx}`,
      },
    ],
    assistant_messages: [],
    next_messages: null,
  });
  let gate: (() => void)[] = [];
  const blockReads = () => {
    readText.mockImplementation(
      () =>
        new Promise<{ ok: false; error: { code: string; message: string } }>((resolve) => {
          gate.push(() => resolve({ ok: false, error: { code: 'test', message: 'done' } }));
        }),
    );
  };
  const releaseAll = () => {
    const pending = gate;
    gate = [];
    for (const fn of pending) fn();
  };
  const readText = vi.fn().mockResolvedValue({
    ok: false,
    error: { code: 'test', message: 'skip' },
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { readAgentHistory: read, readAgentMessageText: readText } },
  });

  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'serial-ses',
      revision: '1',
      runtime_instance_id: 'runtime-s',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 'ser-22',
      turns: [makeTruncatedTurn(22), makeTruncatedTurn(23)],
    },
  });
  const first = renderHook(() => useAgentSession('serial-ses'));
  await act(async () => undefined);
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'serial-ses',
      revision: '1',
      runtime_instance_id: 'runtime-s',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: null,
      turns: Array.from({ length: 22 }, (_, i) => makeTruncatedTurn(i)),
    },
  });
  await act(() => first.result.current.loadOlder());
  first.unmount();

  writeSessionViewportMemory('serial-ses', {
    runtimeInstanceId: 'runtime-s',
    following: false,
    anchorTurnId: 'ser-10',
    anchorViewportOffset: 0,
    scrollTop: 400,
  });
  read.mockResolvedValueOnce({
    ok: true,
    value: {
      session_id: 'serial-ses',
      revision: '1',
      runtime_instance_id: 'runtime-s',
      active: null,
      inbox: { messages: [] },
      next_before_turn_task_id: 'ser-22',
      turns: [makeTruncatedTurn(22), makeTruncatedTurn(23)],
    },
  });

  const second = renderHook(() => useAgentSession('serial-ses'));
  expect(second.result.current.windowStart).toBe(6);
  expect(second.result.current.projection?.turns.at(-1)?.turn.turn_task_id).toBe('ser-16');

  // Block hydration during loadOlder and verify a concurrent loadNewer is rejected.
  blockReads();
  let olderPromise!: Promise<boolean | undefined>;
  let concurrentNewer: boolean | undefined = true;
  await act(async () => {
    olderPromise = second.result.current.loadOlder();
    concurrentNewer = await second.result.current.loadNewer();
  });
  expect(concurrentNewer).toBeUndefined();

  await act(async () => {
    readText.mockResolvedValue({ ok: false, error: { code: 'test', message: 'skip' } });
    releaseAll();
    await olderPromise;
  });
  expect(second.result.current.windowStart).toBe(1);
  expect(second.result.current.projection?.turns.at(-1)?.turn.turn_task_id).toBe('ser-16');

  // Once loadOlder settles, loadNewer advances cleanly from the updated bounds.
  let newerMoved: boolean | undefined;
  await act(async () => {
    newerMoved = await second.result.current.loadNewer();
  });
  expect(newerMoved).toBe(true);
  expect(second.result.current.projection?.turns.at(-1)?.turn.turn_task_id).toBe('ser-21');
  expect(second.result.current.projection?.turns.length).toBeLessThanOrEqual(MAX_MOUNTED_TURNS);
});
