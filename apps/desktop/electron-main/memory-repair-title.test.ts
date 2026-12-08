// @vitest-environment node
import { expect, test } from 'vitest';
import { parseMemoryResult } from '../shared/memory-validation.js';

test('desktop repair previews carry an optional display title on a note change', () => {
  const change = {
    path: 'notes.md',
    expected_hash: 'a'.repeat(64),
    proposed_hash: 'b'.repeat(64),
    changes: ['补齐元数据'],
  };
  const preview = {
    preview_token: 'repair_fixture',
    changes: [change, { ...change, title: '灯带校核顺序' }],
    manual: [],
    rebuild_index: true,
  };
  expect(parseMemoryResult('memory.vault.repair.preview', preview)).toEqual(preview);
  expect(() =>
    parseMemoryResult('memory.vault.repair.preview', {
      ...preview,
      changes: [{ ...change, title: 12 }],
    }),
  ).toThrow('Invalid memory response contract');
});
