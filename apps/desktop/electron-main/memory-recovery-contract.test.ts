// @vitest-environment node
import { expect, test } from 'vitest';
import { parseMemoryResult } from '../shared/memory-validation.js';

const art = 'art_01JAAAAAAAAAAAAAAAAAAAAAAA';
const vault = {
  schema_version: 2,
  scope: 'global',
  directory: 'global',
  exists: true,
  valid: 1,
  invalid: 0,
  rebuilding: false,
  watcher_error: null,
  recent_changes: [],
};
const envelope = {
  schema_version: 2,
  view_id: null,
  session: { subscription_id: art, scope_epoch: '1' },
  graph_generation: art,
  layout_generation: art,
  graph_revision: '1',
  layout_revision: '1',
  sequence: '1',
  base_graph_revision: null,
  snapshot_id: art,
  transaction_id: art,
};

test('Vault status accepts the evaluation day recovery location and previous payloads', () => {
  const recovery = {
    message: '权重评价日已恢复。',
    backup_path: 'weight-day.v1.json.corrupt-example',
  };
  const status = (data: unknown) =>
    parseMemoryResult('memory.vaults.get', { schema_version: 2, vaults: [data] }).vaults[0];
  expect(status(vault)).toEqual(vault);
  const updated = { ...vault, weight_day_recovery: recovery };
  expect(status(updated)).toEqual(updated);
  expect(() => status({ ...vault, weight_day_recovery: { message: 1 } })).toThrow();
});

test('graph transactions include an optional unavailable pin status independently of pending', () => {
  const begin = { kind: 'begin', pending: false, item_count: 2, selected: null };
  const pull = (payload: unknown) =>
    parseMemoryResult('memory.canvas.pull', {
      envelopes: [{ ...envelope, payload }],
      resync: null,
    });
  expect(pull(begin).envelopes[0]?.payload).toEqual(begin);
  const degraded = { ...begin, positions_unavailable: '固定位置暂不可用，已使用自动布局。' };
  expect(pull(degraded).envelopes[0]?.payload).toEqual(degraded);
  expect(() => pull({ ...begin, positions_unavailable: true })).toThrow();
});
