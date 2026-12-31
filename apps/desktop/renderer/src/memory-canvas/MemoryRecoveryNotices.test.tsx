import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import type {
  GraphEnvelope,
  GraphSession,
  MemoryDesktopSnapshot,
  MemoryVaultStatus,
} from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import { backend, envelopes, ok, pair } from './memory-page.test-support';

// Notices Core gives when a control file it keeps beside the Vaults cannot be read (N12-18,
// N12-19): what happened, what still works and what to do are Core's words.

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test('a long cold scan gets a fresh status after its read times out, without restarting the graph', async () => {
  let reads = 0;
  const invoke = backend(
    () => pair,
    (command) => {
      if (command === 'memory.vaults.get' && ++reads === 1) {
        return {
          ok: false,
          error: { code: 'memory.timeout', message: '读取记忆超时，请稍后刷新。' },
        };
      }
      return undefined;
    },
  );
  render(<MemorySettings coreReady />);
  await waitFor(() => expect(reads).toBe(2));
  expect(invoke.mock.calls.filter(([name]) => name === 'memory.canvas.open')).toHaveLength(1);
  expect(screen.queryByRole('alert')).toBeNull();
});

test.each([
  ['memory.timeout', 2],
  ['memory.not_authorized', 1],
])(
  'a persistent status failure stays visible and has a bounded read count for %s',
  async (code, attempts) => {
    let reads = 0;
    backend(
      () => pair,
      (command) => {
        if (command !== 'memory.vaults.get') return undefined;
        reads++;
        return { ok: false, error: { code, message: '记忆库暂不可用。' } };
      },
    );
    render(<MemorySettings coreReady />);
    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(reads).toBe(attempts);
  },
);

const PINS =
  '无法读取已保存的位置。当前画布使用自动布局，暂时不能移动或固定记忆。请检查数据文件夹中的 memory-canvas-pins.v1.json，修复权限或从备份恢复后刷新。';

/** A delta with no items whose begin says whether the pins are readable again. */
function healthDelta(session: GraphSession, first: number, notice: string | null): GraphEnvelope[] {
  const common = {
    session,
    base_graph_revision: '5',
    graph_revision: '6',
    graph_generation: 'art_graph',
    layout_generation: 'art_layout',
    layout_revision: '6',
    schema_version: 2,
    snapshot_id: 'art_snapshot',
    transaction_id: 'art_tx_health',
  } as const;
  return [
    {
      ...common,
      sequence: String(first),
      payload: { kind: 'begin', item_count: 0, pending: false, positions_unavailable: notice },
    },
    { ...common, sequence: String(first + 1), payload: { kind: 'end', item_count: 0 } },
  ];
}

test('the canvas says when saved pins cannot be read and stops saying it once they can', async () => {
  let release = () => {};
  const repaired = new Promise<void>((resolve) => {
    release = resolve;
  });
  let pulled = 0;
  backend(
    () => pair,
    async (command, input: { session?: GraphSession }) => {
      if (command !== 'memory.canvas.pull') return undefined;
      pulled += 1;
      if (pulled === 1) {
        const snapshot = envelopes(input.session!, pair).map((envelope) =>
          envelope.payload.kind === 'begin'
            ? { ...envelope, payload: { ...envelope.payload, positions_unavailable: PINS } }
            : envelope,
        );
        return ok({ envelopes: snapshot, resync: null });
      }
      if (pulled === 2) {
        await repaired;
        return ok({ envelopes: healthDelta(input.session!, 4, null), resync: null });
      }
      return ok({ envelopes: [], resync: null });
    },
  );
  render(<MemorySettings coreReady />);
  const notice = await screen.findByText(PINS);
  expect(notice.getAttribute('role')).toBe('status');
  // Every note is still drawn, in the automatic layout.
  expect(screen.queryByText('正在打开记忆画布…')).toBeNull();

  release();
  await waitFor(() => expect(screen.queryByText(PINS)).toBeNull());
});

test('a weight day started again is explained once, with the kept file', async () => {
  const recovery = {
    message:
      '原权重评价日文件不是有效的 JSON 整数，已原样改名保留。权重从今天起计算。可检查保留文件或恢复备份。',
    backup_path: 'C:/TEMP/memory-association-control/weight-day.v1.json.corrupt-1',
  };
  const vault = (scope: 'global' | 'project'): MemoryVaultStatus => ({
    scope,
    directory: `C:/TEMP/${scope}`,
    exists: true,
    valid: 1,
    invalid: 0,
    rebuilding: false,
    watcher_error: null,
    schema_version: 2,
    recent_changes: [],
    weight_day_recovery: recovery,
  });
  const vaults: MemoryDesktopSnapshot = {
    schema_version: 2,
    vaults: [vault('global'), vault('project')],
  };
  backend(
    () => pair,
    (command) => (command === 'memory.vaults.get' ? ok(vaults) : undefined),
  );
  render(<MemorySettings coreReady />);
  const sidebar = await screen.findByRole('complementary', { name: 'Vault 管理' });
  const shown = await within(sidebar).findAllByText(recovery.message);
  // Both Vaults report it, but there is one evaluation day for all of them.
  expect(shown).toHaveLength(1);
  expect(within(sidebar).getByText(recovery.backup_path)).toBeTruthy();
});
