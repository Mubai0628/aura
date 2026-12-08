import { vi } from 'vitest';
import type {
  GraphDetails,
  GraphEnvelope,
  GraphFacet,
  GraphItem,
  GraphLink,
  GraphNode,
  GraphNodeId,
  GraphOpenRequest,
  GraphPayload,
  GraphPosition,
  GraphSession,
  MemorySettingsSnapshot,
} from '@aura/contracts/generated';

// The memory page against a scripted Core: the canvas session streams one snapshot per open,
// and every other command answers from the table each test passes.

export const ok = (value: unknown) => ({ ok: true, value });
export const refused = (code: string, message: string) => ({
  ok: false,
  error: { code, message },
});
export const memoryId = (n: number) => `mem_${String(n).padStart(26, '0')}`;
export const globalId = (n: number): GraphNodeId => ({ kind: 'global', memory_id: memoryId(n) });
export const GLOBAL_VAULT = { scope: 'global', workspace_id: null } as const;
const configuration: MemorySettingsSnapshot = {
  revision: 1,
  settings: { assist_recall: true },
  issue: null,
};

export function node(id: GraphNodeId, title: string, extra: Partial<GraphNode> = {}): GraphNode {
  return {
    id,
    title,
    dimmed: false,
    neighbors_drawn: 1,
    neighbors_total: 1,
    neighbors_visible: 1,
    offline: false,
    pending: false,
    radius: 8,
    standing: false,
    status: 'active',
    ...extra,
  };
}

export function link(
  a: GraphNodeId,
  b: GraphNodeId,
  facets: GraphFacet[],
  extra: Partial<GraphLink> = {},
): GraphLink {
  return { id: { a, b }, drawn: true, facets: facets.map((facet) => ({ facet })), ...extra };
}

/** A place the automatic layout gave. */
export const at = (x: number, y: number, pin_revision = '0'): GraphPosition => ({
  x,
  y,
  pin_revision,
  placed: false,
  fixed: false,
  home: { x, y },
});

export interface Graph {
  readonly nodes: GraphNode[];
  readonly links: GraphLink[];
  /** What sets a node's place apart from an automatic one, in the nodes' order. */
  readonly places?: readonly Partial<GraphPosition>[];
}

/** One snapshot as Core orders it; `cut` splits its items into two chunks there. */
export function envelopes(session: GraphSession, graph: Graph, cut?: number): GraphEnvelope[] {
  const items: GraphItem[] = [
    ...graph.nodes.map((n): GraphItem => ({ kind: 'put_node', node: n })),
    ...graph.nodes.map((n, i): GraphItem => ({
      kind: 'position',
      id: n.id,
      expected_pin_revision: '0',
      position: { ...at(i * 40, 0), ...graph.places?.[i] },
    })),
    ...graph.links.map((l): GraphItem => ({ kind: 'put_link', link: l })),
  ];
  const chunks = cut === undefined ? [items] : [items.slice(0, cut), items.slice(cut)];
  const payloads: GraphPayload[] = [
    { kind: 'begin', item_count: items.length, pending: false },
    ...chunks.map((chunk): GraphPayload => ({ kind: 'chunk', items: chunk })),
    { kind: 'end', item_count: items.length },
  ];
  return payloads.map((payload, i) => ({
    session,
    payload,
    sequence: String(i + 1),
    base_graph_revision: null,
    graph_revision: '5',
    graph_generation: 'art_graph',
    layout_generation: 'art_layout',
    layout_revision: '5',
    schema_version: 2,
    snapshot_id: 'art_snapshot',
    transaction_id: `art_tx_${session.subscription_id}`,
  }));
}

export function backend(
  graphFor: (request: GraphOpenRequest) => Graph,
  answer: (command: string, input: never) => unknown = () => undefined,
) {
  let opened = 0;
  const queued = new Map<string, Graph>();
  const invoke = vi.fn(async (command: string, input: never) => {
    const custom = await answer(command, input);
    if (custom !== undefined) return custom;
    const request = input as { session?: GraphSession };
    switch (command) {
      case 'memory.vaults.get':
        return ok({ schema_version: 2, vaults: [] });
      case 'memory.settings.get':
      case 'memory.settings.update':
        return ok(configuration);
      case 'memory.canvas.open': {
        const session = { subscription_id: `art_session_${++opened}`, scope_epoch: '1' };
        queued.set(session.subscription_id, graphFor(input as GraphOpenRequest));
        return ok(session);
      }
      case 'memory.canvas.pull': {
        const session = request.session!;
        const graph = queued.get(session.subscription_id);
        queued.delete(session.subscription_id);
        return ok({ envelopes: graph ? envelopes(session, graph) : [], resync: null });
      }
      case 'memory.canvas.hidden':
        return ok({ links: [] });
    }
    return ok(null);
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  return invoke;
}

export const pair: Graph = {
  nodes: [
    node(globalId(1), '构建约定', { content_hash: 'h1' }),
    node(globalId(2), '测试约定', { content_hash: 'h2' }),
  ],
  links: [link(globalId(1), globalId(2), ['association'], { display_tier: 1, q: 0.8 })],
};

export function details(id: GraphNodeId, session: GraphSession): GraphDetails {
  const time = '2026-11-30T08:00:00Z';
  return {
    graph_revision: '5',
    session,
    vault: { kind: 'global' },
    note: {
      hash: 'h1',
      path: 'rules/build.md',
      history: [],
      provenance: null,
      note: {
        body: '# 构建约定\n用 cargo xtask test。',
        metadata: {
          id: id.kind === 'workspace' ? '' : id.memory_id,
          category: 'rules',
          confidence: 1,
          conflicts_with_ids: [],
          created_at: time,
          updated_at: time,
          importance: 3,
          recall_weight: 1,
          related_ids: [],
          schema_version: 1,
          scope: 'global',
          source_events: [],
          source_sessions: [],
          status: 'active',
          supersedes_ids: [],
          tags: [],
        },
      },
    },
  };
}

/** Answers `memory.canvas.details` for any node, leaving other commands to `rest`. */
export const withDetails =
  (rest: (command: string, input: never) => unknown = () => undefined) =>
  (command: string, input: never) =>
    command === 'memory.canvas.details'
      ? ok(
          details(
            (input as { node: GraphNodeId }).node,
            (input as { session: GraphSession }).session,
          ),
        )
      : rest(command, input);
