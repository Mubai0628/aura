// @vitest-environment node
import { expect, test } from 'vitest';
import { isMemoryCommand, isMemoryParams, parseMemoryResult } from '../shared/memory-validation.js';

const vault = { scope: 'global' } as const;
const id = 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV';
const expected_hash = '12'.repeat(32);
const request = { vault, id, expected_hash };

test('forget and restore use a scoped CAS and return an executable inverse', () => {
  for (const [method, inverse, status] of [
    ['memory.vault.forget', 'restore', 'forgotten'],
    ['memory.vault.restore', 'forget', 'active'],
  ] as const) {
    expect(isMemoryCommand(method)).toBe(true);
    expect(isMemoryParams(method, request)).toBe(true);
    expect(isMemoryParams(method, { vault, id })).toBe(false);
    expect(isMemoryParams(method, { ...request, root: 'elsewhere' })).toBe(false);
    const value = { id, hash: expected_hash, status, undo: { action: inverse, request } };
    expect(parseMemoryResult(method, value)).toEqual(value);
  }
  expect(isMemoryParams('memory.vault.forgotten', { vault })).toBe(true);
});

test('canvas tag enumeration needs only the session and graph revision', () => {
  const target = {
    session: { subscription_id: 'art_01JAAAAAAAAAAAAAAAAAAAAAAA', scope_epoch: '1' },
    graph_revision: '2',
  };
  expect(isMemoryParams('memory.canvas.tags', target)).toBe(true);
  expect(isMemoryParams('memory.canvas.tags', { ...target, width: 80, height: 70 })).toBe(false);
});
