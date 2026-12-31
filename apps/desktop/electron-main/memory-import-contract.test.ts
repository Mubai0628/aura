import { expect, test } from 'vitest';
import { coreRoute, mainRoute } from '../shared/generated/routes.js';
import { isMemoryParams, parseMemoryResult } from '../shared/memory-validation.js';

test('the renderer chooses the Vault and picker mode, while only Main can send source paths', () => {
  const vault = { scope: 'global', workspace_id: null };
  const choice = { vault, kind: 'folder', mode: 'aura_native' };
  expect(isMemoryParams('memory.import.choose', choice)).toBe(true);
  expect(isMemoryParams('memory.import.choose', { vault, kind: 'folder' })).toBe(true);
  expect(isMemoryParams('memory.import.choose', { ...choice, mode: 'other_agent' })).toBe(true);
  expect(isMemoryParams('memory.import.choose', { ...choice, mode: 'invalid' })).toBe(false);
  expect(isMemoryParams('memory.import.choose', { ...choice, kind: 'archive' })).toBe(false);
  expect(isMemoryParams('memory.import.choose', { ...choice, paths: ['C:/fixture'] })).toBe(false);
  expect(
    isMemoryParams('memory.import.switch_mode', {
      vault,
      task_id: 'art_00000000000000000000000001',
      mode: 'other_agent',
    }),
  ).toBe(true);
  expect(mainRoute('memory.import.prepare')).toBeUndefined();
  expect(coreRoute('memory.import.prepare')).toBeDefined();
  expect(parseMemoryResult('memory.import.choose', { task: null })).toEqual({ task: null });
  expect(() =>
    parseMemoryResult('memory.import.choose', { task: null, paths: ['C:/fixture'] }),
  ).toThrow('Invalid memory response contract');
});

test('supports scan progress without a path or body and rejects negative batch offsets', () => {
  const vault = { scope: 'global', workspace_id: null };
  const task_id = 'art_00000000000000000000000001';
  const task = {
    task_id,
    phase: 'scanning',
    total: 10,
    checked: 2,
    vault_checked: 64,
    vault_total: 64,
    selected: 1,
    imported: 0,
    next_after: null,
    entries: [],
  };
  expect(parseMemoryResult('memory.import.choose', { task })).toEqual({ task });
  expect(isMemoryParams('memory.import.advance', { vault, task_id, scan_after: 0 })).toBe(true);
  expect(isMemoryParams('memory.import.advance', { vault, task_id, scan_after: -1 })).toBe(false);
  expect(isMemoryParams('memory.import.advance', { vault, task_id })).toBe(true);
  expect(() =>
    parseMemoryResult('memory.import.get', { task: { ...task, body: 'sample' } }),
  ).toThrow();
  const legacy = { task_id, total: 1, imported: 0, selected: 1, entries: [] };
  expect(
    parseMemoryResult('memory.import.get', { task: { ...legacy, phase: 'preview' } }).task?.phase,
  ).toBe('preview');
});

test('validates memory.maintenance.retry request and action result on both surfaces', () => {
  const session_id = 'ses_01MAC9CEHRMACD97N9M9MPFGA2';
  const turn_task_id = 'trn_01MB65PJVPKKXF3C531861GJ16';
  expect(mainRoute('memory.maintenance.retry')).toBeDefined();
  expect(coreRoute('memory.maintenance.retry')).toBeDefined();
  expect(isMemoryParams('memory.maintenance.retry', { session_id, turn_task_id })).toBe(true);
  expect(isMemoryParams('memory.maintenance.retry', { session_id })).toBe(false);
  expect(
    isMemoryParams('memory.maintenance.retry', { session_id, turn_task_id, extra: true }),
  ).toBe(false);
  expect(
    parseMemoryResult('memory.maintenance.retry', {
      completed: true,
      message: '已开始重新整理本轮记忆。',
    }),
  ).toEqual({ completed: true, message: '已开始重新整理本轮记忆。' });
  expect(() =>
    parseMemoryResult('memory.maintenance.retry', { completed: true, message: 'ok', extra: 1 }),
  ).toThrow('Invalid memory response contract');
});
