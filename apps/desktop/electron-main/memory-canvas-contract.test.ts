import type { IpcErrorEnvelope } from '@aura/contracts/generated';
import { expect, test, vi } from 'vitest';
import { isMemoryCommand, isMemoryParams, parseMemoryResult } from '../shared/memory-validation.js';
import { memoryBridge } from '../preload/memory.js';

test('canvas snapshot opens over the generated memory bridge with precise counters', async () => {
  const id = 'art_01JAAAAAAAAAAAAAAAAAAAAAAA';
  let scope_epoch: unknown = '18446744073709551615';
  const send = vi.fn(async () => ({ ok: true, value: { subscription_id: id, scope_epoch } }));
  const bridge = memoryBridge(
    send,
    (code, message) => ({ code, message, retryable: false }) as IpcErrorEnvelope,
    (reply): reply is IpcErrorEnvelope =>
      typeof reply === 'object' && reply !== null && 'code' in reply && 'message' in reply,
  );
  expect(await bridge.invoke('memory.canvas.open', {})).toMatchObject({
    ok: true,
    value: { scope_epoch: '18446744073709551615' },
  });
  for (const invalid of [Number.MAX_SAFE_INTEGER, '18446744073709551616', '01', '1\n']) {
    scope_epoch = invalid;
    expect(await bridge.invoke('memory.canvas.open', {})).toMatchObject({
      ok: false,
      error: { code: 'memory.invalid_response' },
    });
  }
  expect(send).toHaveBeenCalledTimes(5);
});

test('list and neighbor requests validate both ends of the same page size range', () => {
  const session = { subscription_id: 'art_01JAAAAAAAAAAAAAAAAAAAAAAA', scope_epoch: '1' };
  const node = { kind: 'global', memory_id: 'mem_01JAAAAAAAAAAAAAAAAAAAAAAA' };
  for (const [limit, valid] of [
    [1, true],
    [128, true],
    [0, false],
    [129, false],
  ] as const) {
    const request = { session, graph_revision: '2', limit };
    expect(isMemoryParams('memory.canvas.list', request)).toBe(valid);
    expect(isMemoryParams('memory.canvas.neighbors', { ...request, node })).toBe(valid);
  }
});

test('the memory bridge validates placement batches and their home coordinates', () => {
  const command = 'memory.canvas.place';
  expect(isMemoryCommand(command)).toBe(true);
  expect(isMemoryCommand('memory.canvas.pin')).toBe(false);
  if (!isMemoryCommand(command)) throw new Error('unregistered canvas placement route');
  const session = { subscription_id: 'art_01JAAAAAAAAAAAAAAAAAAAAAAA', scope_epoch: '1' };
  const node = { kind: 'global', memory_id: 'mem_01JAAAAAAAAAAAAAAAAAAAAAAA' };
  const at = { x: 10, y: -25 };
  const place = { node, expected_pin_revision: '0', at, fixed: true };
  const request = { session, graph_revision: '0', places: [place] };
  expect(isMemoryParams(command, request)).toBe(true);
  expect(isMemoryParams(command, { ...request, places: [] })).toBe(false);
  expect(
    isMemoryParams(command, { ...request, places: Array.from({ length: 513 }, () => place) }),
  ).toBe(false);
  expect(
    isMemoryParams(command, { ...request, places: [{ ...place, at: { x: NaN, y: 0 } }] }),
  ).toBe(false);
  expect(isMemoryParams(command, { ...request, places: [{ ...place, at: null }] })).toBe(false);
  expect(
    isMemoryParams(command, { ...request, places: [{ ...place, at: null, fixed: false }] }),
  ).toBe(true);
  const position = { ...at, home: { x: 0, y: 0 }, placed: true, fixed: true, pin_revision: '1' };
  const result = { session, places: [{ node, position }] };
  expect(parseMemoryResult(command, result)).toEqual(result);
  expect(() =>
    parseMemoryResult(command, {
      session,
      places: [{ node, position: { ...position, home: undefined } }],
    }),
  ).toThrow('Invalid memory response contract');
});
