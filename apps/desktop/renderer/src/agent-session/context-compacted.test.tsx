import type { AgentTurnView } from '@aura/contracts/generated';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';
import { ContextCleared, ContextCompacted, ContextCompactionFailed } from './ContextCompacted';
import { turnTimeline } from './turn-timeline';

afterEach(cleanup);

const step = (
  id: string,
  at: string,
  compacted?: { manual: boolean; retained_recent_tokens: number },
  cleared?: {
    cleared_tool_results: number;
    input_tokens_before: number;
    input_tokens_after: number;
  },
  failed?: { code: string; at: string },
) =>
  ({
    model_step_id: id,
    at,
    text: '',
    reasoning: '想一想',
    tool_call_ids: [],
    ...(compacted ? { context_compacted: compacted } : {}),
    ...(cleared ? { context_cleared: cleared } : {}),
    ...(failed ? { context_compaction_failed: failed } : {}),
  }) as unknown as AgentTurnView['assistant_messages'][number];

test('a step prepared after a compaction is preceded by a line that says so', () => {
  const item = {
    turn: { root_user_event_id: 'evt_root' },
    user_messages: [],
    assistant_messages: [
      step('stp_1', '2026-10-20T10:00:00Z'),
      step('stp_2', '2026-10-20T10:01:00Z', { manual: false, retained_recent_tokens: 48_000 }),
    ],
  } as unknown as AgentTurnView;
  const blocks = turnTimeline(item, new Map(), undefined);
  expect(blocks.map((block) => block.kind)).toEqual(['process', 'compacted', 'process']);
});

test('the line names who compacted and how much recent history stayed', () => {
  const { unmount } = render(
    <ContextCompacted compacted={{ manual: false, retained_recent_tokens: 48_000 }} />,
  );
  expect(screen.getByRole('note').textContent).toBe(
    '上下文接近上限，已自动压缩：较早的内容换成了摘要，最近约 4.8万 tokens 原样保留。',
  );
  unmount();
  render(<ContextCompacted compacted={{ manual: true, retained_recent_tokens: 0 }} />);
  expect(screen.getByRole('note').textContent).toBe(
    '已按你的要求压缩上下文：较早的内容换成了摘要。',
  );
});

test('a summary and a reference-only request are distinguished without implying deletion', () => {
  const { unmount } = render(
    <ContextCompacted
      compacted={{
        manual: false,
        retained_recent_tokens: 26_000,
        input_tokens_before: 83_000,
        input_tokens_after: 48_000,
        cleared_tool_results: 12,
      }}
    />,
  );
  expect(screen.getByRole('note').textContent).toBe(
    '上下文接近上限，已自动压缩（约 8.3万 → 4.8万 tokens）：12 项工具结果改为按需读取，较早的内容换成了摘要，最近约 2.6万 tokens 原样保留。',
  );
  unmount();
  render(
    <ContextCleared
      cleared={{ cleared_tool_results: 4, input_tokens_before: 83_000, input_tokens_after: 61_000 }}
    />,
  );
  expect(screen.getByRole('note', { name: '工具结果按需读取' }).textContent).toBe(
    '4 项工具结果改为按需读取（约 8.3万 → 6.1万 tokens）。',
  );
});

test('a step whose request cleared older results is preceded by its line', () => {
  const item = {
    turn: { root_user_event_id: 'evt_root' },
    user_messages: [],
    assistant_messages: [
      step('stp_1', '2026-10-22T10:00:00Z'),
      step('stp_2', '2026-10-22T10:01:00Z', undefined, {
        cleared_tool_results: 4,
        input_tokens_before: 83_000,
        input_tokens_after: 61_000,
      }),
    ],
  } as unknown as AgentTurnView;
  const blocks = turnTimeline(item, new Map(), undefined);
  expect(blocks.map((block) => block.kind)).toEqual(['process', 'compacted', 'process']);
});

test('a failed automatic compaction shows a non-blocking notice with a readable reason', () => {
  const item = {
    turn: { root_user_event_id: 'evt_root' },
    user_messages: [],
    assistant_messages: [
      step('stp_1', '2026-10-22T10:00:00Z'),
      step('stp_2', '2026-10-22T10:01:00Z', undefined, undefined, {
        code: 'context.compaction.model_output_invalid.no_text',
        at: '2026-10-22T10:01:00Z',
      }),
    ],
  } as unknown as AgentTurnView;
  expect(turnTimeline(item, new Map(), undefined).map((block) => block.kind)).toEqual([
    'process',
    'compacted',
    'process',
  ]);
  for (const [code, expected] of [
    ['context.compaction.model_output_invalid.no_text', '摘要输出未通过校验'],
    ['context.compaction_window_insufficient', '窗口余量不足'],
    ['transport.request_timeout', '请求超时'],
    ['transport.connection_reset', '模型连接异常'],
    ['context.compaction.unknown', '未生成有效摘要'],
  ] as const) {
    const { unmount } = render(
      <ContextCompactionFailed failed={{ code, at: '2026-10-22T10:01:00Z' }} />,
    );
    expect(screen.getByRole('note', { name: '自动压缩未完成' }).textContent).toBe(
      `本次自动压缩未完成（${expected}），已保留当前上下文继续执行。`,
    );
    unmount();
  }
});
