import { expect, test } from 'vitest';
import { coreRoute, mainRoute } from '../shared/generated/routes.js';
import { isMemoryParams, parseMemoryResult } from '../shared/memory-validation.js';

test('the renderer chooses the Vault and picker mode, while only Main can send source paths', () => {
  const vault = { scope: 'global', workspace_id: null };
  const choice = { vault, kind: 'folder' };
  expect(isMemoryParams('memory.import.choose', choice)).toBe(true);
  expect(isMemoryParams('memory.import.choose', { ...choice, kind: 'archive' })).toBe(false);
  expect(isMemoryParams('memory.import.choose', { ...choice, paths: ['C:/fixture'] })).toBe(false);
  expect(mainRoute('memory.import.prepare')).toBeUndefined();
  expect(coreRoute('memory.import.prepare')).toBeDefined();
  expect(parseMemoryResult('memory.import.choose', { task: null })).toEqual({ task: null });
  expect(() =>
    parseMemoryResult('memory.import.choose', { task: null, paths: ['C:/fixture'] }),
  ).toThrow('Invalid memory response contract');
});
