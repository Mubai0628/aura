import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type {
  GraphEnvelope,
  GraphItem,
  GraphNodeId,
  GraphSession,
} from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import { resetUiSettingsForTests } from '../ui-settings-store';
import {
  at,
  backend,
  details,
  envelopes,
  globalId,
  link,
  memoryId,
  node,
  ok,
  pair,
  refused,
} from './memory-page.test-support';

afterEach(() => {
  cleanup();
  resetUiSettingsForTests();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function deltaEnvelopes(
  session: GraphSession,
  baseSeq: number,
  baseRev: number,
  nextRev: number,
  items: GraphItem[],
): GraphEnvelope[] {
  const base = {
    session,
    base_graph_revision: String(baseRev),
    graph_revision: String(nextRev),
    graph_generation: 'art_graph',
    layout_generation: 'art_layout',
    layout_revision: String(baseRev),
    schema_version: 2 as const,
    snapshot_id: 'art_snapshot',
    transaction_id: `art_tx_delta_${nextRev}`,
  };
  return [
    {
      ...base,
      sequence: String(baseSeq + 1),
      payload: { kind: 'begin', item_count: items.length, pending: false },
    },
    { ...base, sequence: String(baseSeq + 2), payload: { kind: 'chunk', items } },
    { ...base, sequence: String(baseSeq + 3), payload: { kind: 'end', item_count: items.length } },
  ];
}

test('常驻 toggle stays disabled until canvas confirms the new hash, keeps NoteCard visible, and ignores spam clicks', async () => {
  let resolveStanding!: (reply: unknown) => void;
  let activeSession: GraphSession | undefined;
  let pulledOnce = false;
  let currentHash = 'h1';
  let pendingDelta: GraphEnvelope[] | undefined;

  const invoke = backend(
    () => pair,
    (command, input: { node?: GraphNodeId; session?: GraphSession; expected_hash?: string }) => {
      if (command === 'memory.canvas.pull' && input.session) {
        activeSession = input.session;
        if (!pulledOnce) {
          pulledOnce = true;
          return ok({ envelopes: envelopes(input.session, pair), resync: null });
        }
        if (pendingDelta) {
          const out = pendingDelta;
          pendingDelta = undefined;
          return ok({ envelopes: out, resync: null });
        }
        return ok({ envelopes: [], resync: null });
      }
      if (command === 'memory.canvas.details' && input.node && input.session) {
        const d = details(input.node, input.session);
        d.note.hash = currentHash;
        return ok(d);
      }
      if (command === 'memory.vault.standing.set') {
        return new Promise((resolve) => {
          resolveStanding = resolve;
        });
      }
      return undefined;
    },
  );

  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /构建约定/u }));
  const panel = await screen.findByRole('complementary', { name: '记忆详情' });
  const toggle = await within(panel).findByRole<HTMLButtonElement>('switch', {
    name: '常驻 rules/build.md',
  });

  // Red-team: 10 same-tick rapid clicks while standing RPC is in flight.
  for (let i = 0; i < 10; i++) {
    fireEvent.click(toggle);
  }
  expect(toggle.disabled).toBe(true);
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'memory.vault.standing.set')).toHaveLength(1);
  // NoteCard body must stay rendered without collapsing to Waiting.
  expect(within(panel).getByText(/cargo xtask test/u)).toBeTruthy();

  // Resolve backend standing.set with new hash `h2`, before canvas confirms.
  currentHash = 'h2';
  await act(async () => {
    resolveStanding(
      ok({
        id: memoryId(1),
        title: '构建约定',
        path: 'rules/build.md',
        hash: 'h2',
        status: 'active',
        enabled: true,
      }),
    );
    await Promise.resolve();
  });
  expect(toggle.disabled).toBe(true);
  expect(toggle.getAttribute('aria-checked')).toBe('true');
  // Clicking again during syncing phase must still be ignored.
  fireEvent.click(toggle);
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'memory.vault.standing.set')).toHaveLength(1);
  expect(within(panel).getByText(/cargo xtask test/u)).toBeTruthy();
  expect(within(panel).queryByText('正在读取…')).toBeNull();

  // Push canvas delta confirming standing=true & content_hash=h2.
  pendingDelta = deltaEnvelopes(activeSession!, 3, 5, 6, [
    {
      kind: 'put_node',
      node: node(globalId(1), '构建约定', { content_hash: 'h2', standing: true }),
    },
  ]);
  await waitFor(() => expect(toggle.disabled).toBe(false));
  expect(toggle.getAttribute('aria-checked')).toBe('true');
  expect(within(panel).queryByRole('alert')).toBeNull();

  // Second click now sends the NEW hash `h2`, never the stale `h1`.
  fireEvent.click(toggle);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vault.standing.set', {
      vault: { scope: 'global', workspace_id: null },
      id: memoryId(1),
      expected_hash: 'h2',
      enabled: false,
    }),
  );
  await act(async () => {
    resolveStanding(
      ok({
        id: memoryId(1),
        title: '构建约定',
        path: 'rules/build.md',
        hash: 'h3',
        status: 'active',
        enabled: false,
      }),
    );
    await Promise.resolve();
  });
});

test('常驻 toggle failure rolls back, re-enables switch, and shows alert', async () => {
  backend(
    () => pair,
    (command, input: { node?: GraphNodeId; session?: GraphSession }) => {
      if (command === 'memory.canvas.details' && input.node && input.session) {
        return ok(details(input.node, input.session));
      }
      if (command === 'memory.vault.standing.set') {
        return refused('memory.conflict', '笔记已经变化，本次修改未覆盖新版本。');
      }
      return undefined;
    },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /构建约定/u }));
  const panel = await screen.findByRole('complementary', { name: '记忆详情' });
  const toggle = await within(panel).findByRole<HTMLButtonElement>('switch', {
    name: '常驻 rules/build.md',
  });
  await userEvent.click(toggle);
  expect((await within(panel).findByRole('alert')).textContent).toContain('笔记已经变化');
  await waitFor(() => expect(toggle.disabled).toBe(false));
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});

test('switching notes while 常驻 is in flight leaves the second note usable and uncorrupted', async () => {
  let resolveFirst!: (reply: unknown) => void;
  backend(
    () => pair,
    (command, input: { node?: GraphNodeId; session?: GraphSession; id?: string }) => {
      if (command === 'memory.canvas.details' && input.node && input.session) {
        const d = details(input.node, input.session);
        d.note.hash =
          input.node.kind === 'global' && input.node.memory_id === memoryId(2) ? 'h2' : 'h1';
        d.note.path =
          input.node.kind === 'global' && input.node.memory_id === memoryId(2)
            ? 'rules/test.md'
            : 'rules/build.md';
        return ok(d);
      }
      if (command === 'memory.vault.standing.set') {
        if (input.id === memoryId(1)) {
          return new Promise((resolve) => {
            resolveFirst = resolve;
          });
        }
        return ok({
          id: input.id,
          title: '测试约定',
          path: 'rules/test.md',
          hash: 'h2-on',
          status: 'active',
          enabled: true,
        });
      }
      return undefined;
    },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: /构建约定/u }));
  const panel1 = await screen.findByRole('complementary', { name: '记忆详情' });
  const toggle1 = await within(panel1).findByRole<HTMLButtonElement>('switch', {
    name: '常驻 rules/build.md',
  });
  fireEvent.click(toggle1);
  expect(toggle1.disabled).toBe(true);

  await userEvent.click(within(list).getByRole('button', { name: /测试约定/u }));
  const panel2 = await screen.findByRole('complementary', { name: '记忆详情' });
  const toggle2 = await within(panel2).findByRole<HTMLButtonElement>('switch', {
    name: '常驻 rules/test.md',
  });
  expect(toggle2.disabled).toBe(false);

  // First note settles late; second note must remain unaffected.
  await act(async () => {
    resolveFirst(
      ok({
        id: memoryId(1),
        title: '构建约定',
        path: 'rules/build.md',
        hash: 'h1-on',
        status: 'active',
        enabled: true,
      }),
    );
    await Promise.resolve();
  });
  expect(toggle2.getAttribute('aria-checked')).toBe('false');
  expect(toggle2.disabled).toBe(false);
});

test('LinkCard stays visible without Waiting flash when endpoint content_hash changes', async () => {
  let activeSession: GraphSession | undefined;
  let pulledOnce = false;
  let pendingDelta: GraphEnvelope[] | undefined;
  const invoke = backend(
    () => pair,
    (command, input: { session?: GraphSession }) => {
      if (command === 'memory.canvas.pull' && input.session) {
        activeSession = input.session;
        if (!pulledOnce) {
          pulledOnce = true;
          return ok({ envelopes: envelopes(input.session, pair), resync: null });
        }
        if (pendingDelta) {
          const out = pendingDelta;
          pendingDelta = undefined;
          return ok({ envelopes: out, resync: null });
        }
        return ok({ envelopes: [], resync: null });
      }
      if (command === 'memory.canvas.explain') {
        return ok({
          session: input.session,
          graph_revision: '5',
          facet: 'association',
          core: 0.8,
          strength: 0.82,
          time: 0,
          path: 1,
          tags: 0,
          source: 0,
          shared_key: 'xtask',
          endpoint_hashes: ['h1', 'h2'],
          pending: false,
        });
      }
      return undefined;
    },
  );
  // Render LinkCard directly via InspectorCard wrapper props to test endpoint hash updates cleanly.
  const { MemoryInspector } = await import('./MemoryInspector');
  const { buildScene } = await import('./scene');
  const { emptyGraph } = await import('./graph-store');
  const makeProps = (endpointHashes: [string, string], version: number) => {
    const g = {
      nodes: [
        node(globalId(1), '构建约定', { content_hash: endpointHashes[0] }),
        node(globalId(2), '测试约定', { content_hash: endpointHashes[1] }),
      ],
      links: [
        link(globalId(1), globalId(2), ['association'], {
          display_tier: 1,
          q: 0.8,
          endpoint_hashes: endpointHashes,
        }),
      ],
    };
    const state = {
      ...emptyGraph(activeSession ?? { subscription_id: 's1', scope_epoch: '1' }),
      revision: String(5 + version),
      layoutRevision: String(5 + version),
      nodes: new Map(g.nodes.map((n) => [`g:${n.id.kind === 'global' ? n.id.memory_id : ''}`, n])),
      links: new Map([['link1', g.links[0]!]]),
      positions: new Map(
        g.nodes.map((n, i) => [`g:${n.id.kind === 'global' ? n.id.memory_id : ''}`, at(i * 40, 0)]),
      ),
      pending: false,
      version,
    };
    const scene = buildScene(state);
    return {
      scene,
      state,
      memory: {
        call: async (cmd: string, params: unknown) => {
          const res = await invoke(cmd, params as never);
          if (!res.ok) throw new Error('failed');
          return res.value;
        },
      } as never,
      selected: undefined,
      selectedLink: 0,
      busy: false,
      failure: (_c: unknown, f: string) => f,
      onClose: vi.fn(),
      onSelect: vi.fn(),
      onEnterProject: vi.fn(),
      onLinkFrom: vi.fn(),
      onFix: vi.fn(),
      onPutBack: vi.fn(),
      onForget: vi.fn(),
      onHide: vi.fn(),
      onRemoveLink: vi.fn(),
      onRefresh: vi.fn(),
    };
  };
  const view = render(<MemoryInspector {...makeProps(['h1', 'h2'], 1)} />);
  await screen.findByRole('complementary', { name: '关联依据' });
  await waitFor(() => expect(screen.queryByText('正在读取…')).toBeNull());

  // Endpoint hash changes after standing toggle; LinkCard must NOT flash Waiting.
  invoke.mockImplementationOnce(() => new Promise(() => {}));
  view.rerender(<MemoryInspector {...makeProps(['h1-standing', 'h2'], 2)} />);
  expect(screen.queryByText('正在读取…')).toBeNull();
  void pendingDelta;
});

test('source_changed_during_transfer resync keeps the visible canvas while scope_changed clears it', async () => {
  let pulls = 0;
  let releaseSourceChange!: () => void;
  let releaseAfterSourceChange!: () => void;
  let releaseScopeChange!: () => void;
  let releaseAfterScopeChange!: () => void;
  const holdSourceChange = new Promise<void>((resolve) => {
    releaseSourceChange = resolve;
  });
  const holdAfterSourceChange = new Promise<void>((resolve) => {
    releaseAfterSourceChange = resolve;
  });
  const holdScopeChange = new Promise<void>((resolve) => {
    releaseScopeChange = resolve;
  });
  const holdAfterScopeChange = new Promise<void>((resolve) => {
    releaseAfterScopeChange = resolve;
  });
  backend(
    () => pair,
    async (command, input: { session?: GraphSession }) => {
      if (command !== 'memory.canvas.pull' || !input.session) return undefined;
      pulls += 1;
      if (pulls === 1) {
        return ok({ envelopes: envelopes(input.session, pair), resync: null });
      }
      if (pulls === 2) {
        await holdSourceChange;
        return ok({ envelopes: [], resync: 'source_changed_during_transfer' });
      }
      if (pulls === 3) {
        await holdAfterSourceChange;
        return ok({ envelopes: envelopes(input.session, pair), resync: null });
      }
      if (pulls === 4) {
        await holdScopeChange;
        return ok({ envelopes: [], resync: 'scope_changed' });
      }
      if (pulls === 5) {
        await holdAfterScopeChange;
        return ok({ envelopes: envelopes(input.session, pair), resync: null });
      }
      return ok({ envelopes: [], resync: null });
    },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  await screen.findByRole('list', { name: '记忆列表' });
  expect(screen.getByText('构建约定')).toBeTruthy();

  // source_changed_during_transfer while replacement snapshot is still pending: canvas stays visible.
  await act(async () => {
    releaseSourceChange();
    await Promise.resolve();
  });
  await waitFor(() => expect(pulls).toBe(3));
  expect(screen.queryByText('正在打开记忆画布…')).toBeNull();
  expect(screen.getByText('构建约定')).toBeTruthy();

  // Let replacement snapshot commit.
  await act(async () => {
    releaseAfterSourceChange();
    await Promise.resolve();
  });
  await waitFor(() => expect(pulls).toBe(4));

  // scope_changed while replacement snapshot is pending: canvas MUST clear to opening state.
  await act(async () => {
    releaseScopeChange();
    await Promise.resolve();
  });
  expect(await screen.findByText('正在打开记忆画布…')).toBeTruthy();
  expect(screen.queryByText('构建约定')).toBeNull();
  releaseAfterScopeChange();
});

test('载入动画 switch disables while uiSettings save is pending and ignores rapid clicks', async () => {
  let resolveSave!: (reply: unknown) => void;
  const updateUiSettings = vi.fn(
    () =>
      new Promise((resolve) => {
        resolveSave = resolve;
      }),
  );
  const getUiSettings = vi.fn().mockResolvedValue({
    ok: true,
    value: {
      revision: 1,
      settings: {
        show_debug_information: false,
        default_terminal: 'power_shell',
        memory_entrance: true,
      },
      issue: null,
    },
  });
  backend(() => pair);
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        ...(window.aura?.v1 ?? {}),
        getUiSettings,
        updateUiSettings,
      },
    },
  });
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  const switchEl = await screen.findByRole<HTMLButtonElement>('switch', { name: '载入动画' });
  await waitFor(() => expect(switchEl.disabled).toBe(false));
  for (let i = 0; i < 6; i++) fireEvent.click(switchEl);
  expect(switchEl.disabled).toBe(true);
  expect(updateUiSettings).toHaveBeenCalledTimes(1);

  await act(async () => {
    resolveSave({
      ok: true,
      value: {
        revision: 2,
        settings: {
          show_debug_information: false,
          default_terminal: 'power_shell',
          memory_entrance: false,
        },
        issue: null,
      },
    });
    await Promise.resolve();
  });
  await waitFor(() => expect(switchEl.disabled).toBe(false));
  expect(switchEl.getAttribute('aria-checked')).toBe('false');
});
