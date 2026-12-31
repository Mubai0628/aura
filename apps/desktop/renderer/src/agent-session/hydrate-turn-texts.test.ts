import type { AgentTurnView } from '@aura/contracts/generated';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { hydrateTurnsText } from './hydrate-turn-texts';
import {
  cachedBody,
  clearMessageTextCache,
  pageCacheKey,
  queueId,
  utf8Bytes,
} from './message-text-cache';

const readText = vi.fn();

beforeEach(() => {
  clearMessageTextCache();
  readText.mockReset();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { readAgentMessageText: readText } },
  });
});

afterEach(() => {
  clearMessageTextCache();
});

function makeTurn(turnId: string, fullUser: string, fullFinal?: string): AgentTurnView {
  const userPreview = fullUser.slice(0, 12);
  const finalPreview = fullFinal?.slice(0, 12) ?? '';
  return {
    turn: {
      turn_task_id: turnId,
      session_id: 'ses_h',
      state: { state: 'completed', final_report: finalPreview },
    },
    user_messages: [
      {
        event_id: `${turnId}_u`,
        text: userPreview,
        total_bytes: utf8Bytes(fullUser),
        sealed_revision: `rev_${turnId}_u`,
      },
    ],
    assistant_messages: fullFinal
      ? [
          {
            model_step_id: `${turnId}_a`,
            text: finalPreview,
            text_total_bytes: utf8Bytes(fullFinal),
            partial: false,
            sealed_revision: `rev_${turnId}_a`,
            tool_call_ids: [],
          },
        ]
      : [],
    final_text_source: fullFinal
      ? { kind: 'assistant_step', model_step_id: `${turnId}_a` }
      : undefined,
  } as unknown as AgentTurnView;
}

test('hydrateTurnsText caches truncated sealed user and final bodies and skips cached entries', async () => {
  const userBody = '用户长消息内容-'.repeat(40);
  const finalBody = '模型最终答复内容-'.repeat(40);
  const turn = makeTurn('t1', userBody, finalBody);

  readText.mockImplementation(async (req: { source: { kind: string }; offset: number }) => {
    const full = req.source.kind === 'user' ? userBody : finalBody;
    return {
      ok: true,
      value: {
        source: req.source,
        body_id: null,
        from_offset: req.offset,
        total_bytes: utf8Bytes(full),
        sealed_revision: req.source.kind === 'user' ? 'rev_t1_u' : 'rev_t1_a',
        text: full,
      },
    };
  });

  await hydrateTurnsText('ses_h', [turn], { concurrency: 2 });
  expect(readText).toHaveBeenCalledTimes(2);

  const userKey = pageCacheKey(
    queueId('ses_h', { kind: 'user', event_id: 't1_u' }),
    'rev_t1_u',
    utf8Bytes(userBody),
  );
  const finalKey = pageCacheKey(
    queueId('ses_h', { kind: 'assistant', model_step_id: 't1_a' }),
    'rev_t1_a',
    utf8Bytes(finalBody),
  );
  expect(cachedBody(userKey, userBody.slice(0, 12), utf8Bytes(userBody))).toBe(userBody);
  expect(cachedBody(finalKey, finalBody.slice(0, 12), utf8Bytes(finalBody))).toBe(finalBody);

  // Calling again skips already-cached sources without hitting IPC.
  await hydrateTurnsText('ses_h', [turn], { concurrency: 2 });
  expect(readText).toHaveBeenCalledTimes(2);
});

test('hydrateTurnsText swallows transport errors and respects abort signals', async () => {
  const body = '错误容忍内容-'.repeat(20);
  const turn = makeTurn('t2', body);
  readText.mockRejectedValueOnce(new Error('network down'));
  await expect(hydrateTurnsText('ses_h', [turn])).resolves.toBeUndefined();

  const controller = new AbortController();
  controller.abort();
  await hydrateTurnsText('ses_h', [turn], { signal: controller.signal });
  expect(readText).toHaveBeenCalledTimes(1);
});
