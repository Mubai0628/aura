import { describe, expect, it } from 'vitest';
import type {
  GraphEnvelope,
  GraphItem,
  GraphNode,
  GraphNodeId,
  GraphPayload,
  GraphSession,
} from '@aura/contracts/generated';
import { GraphAssembler, emptyGraph, linkKey, nodeKey } from './graph-store';
import { at } from './memory-page.test-support';

const session: GraphSession = { subscription_id: 'art_session', scope_epoch: '1' };
const id = (n: number): GraphNodeId => ({
  kind: 'global',
  memory_id: `mem_${String(n).padStart(26, '0')}`,
});
const node = (n: number): GraphNode => ({
  id: id(n),
  title: `note ${n}`,
  dimmed: false,
  neighbors_drawn: 0,
  neighbors_total: 0,
  neighbors_visible: 0,
  offline: false,
  pending: false,
  radius: 6,
  standing: false,
});

function transaction(
  first: number,
  revision: string,
  base: string | null,
  items: GraphItem[],
  split = 1,
): GraphEnvelope[] {
  const payloads: GraphPayload[] = [{ kind: 'begin', item_count: items.length, pending: false }];
  for (let i = 0; i < items.length; i += split) {
    payloads.push({ kind: 'chunk', items: items.slice(i, i + split) });
  }
  payloads.push({ kind: 'end', item_count: items.length });
  return payloads.map((payload, offset) => ({
    session,
    payload,
    sequence: String(first + offset),
    base_graph_revision: base,
    graph_revision: revision,
    graph_generation: 'art_graph',
    layout_generation: 'art_layout',
    layout_revision: revision,
    schema_version: 2,
    snapshot_id: 'art_snapshot',
    transaction_id: `art_tx_${revision}`,
  }));
}

describe('GraphAssembler', () => {
  it('rejects a delayed or missing revision even with contiguous envelope numbers', () => {
    for (const incoming of ['3', '7']) {
      const assembler = new GraphAssembler(emptyGraph(session));
      const first = transaction(1, '5', null, [{ kind: 'put_node', node: node(1) }]);
      first.forEach((envelope) => assembler.apply(envelope));
      const stale = transaction(first.length + 1, incoming, '5', [
        { kind: 'remove_node', id: id(1) },
      ]);
      expect(assembler.apply(stale[0]!).kind).toBe('resync');
      expect(assembler.current.revision).toBe('5');
    }
  });

  it('checks every chunk identity and keeps unchanged layers on a layout-only update', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const first = transaction(1, '5', null, [{ kind: 'put_node', node: node(1) }]);
    first.forEach((envelope) => assembler.apply(envelope));
    const before = assembler.current;
    const position = transaction(first.length + 1, '5', '5', [
      { kind: 'position', id: id(1), position: at(40, 60), expected_pin_revision: '0' },
    ]).map((item) => ({ ...item, layout_revision: '6' }));
    position.forEach((envelope) => assembler.apply(envelope));
    expect(assembler.current.nodes).toBe(before.nodes);
    expect(assembler.current.links).toBe(before.links);
    expect(assembler.current.positions.get(nodeKey(id(1)))?.x).toBe(40);
    const mixed = transaction(first.length + position.length + 1, '6', '5', [
      { kind: 'remove_node', id: id(1) },
    ]);
    assembler.apply(mixed[0]!);
    expect(assembler.apply({ ...mixed[1]!, graph_generation: 'other' }).kind).toBe('resync');
    expect(assembler.current.nodes.size).toBe(1);
  });

  it('shows nothing until a snapshot ends, then swaps it in whole', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const envelopes = transaction(1, '5', null, [
      { kind: 'put_node', node: node(1) },
      { kind: 'put_node', node: node(2) },
      { kind: 'put_link', link: { id: { a: id(1), b: id(2) }, drawn: true, facets: [] } },
    ]);
    for (const envelope of envelopes.slice(0, -1)) {
      expect(assembler.apply(envelope).kind).toBe('staged');
      expect(assembler.current.nodes.size).toBe(0);
    }
    const done = assembler.apply(envelopes.at(-1)!);
    expect(done.kind).toBe('committed');
    expect(assembler.current.revision).toBe('5');
    expect(assembler.current.nodes.size).toBe(2);
    expect(assembler.current.links.has(linkKey({ a: id(2), b: id(1) }))).toBe(true);
    expect(assembler.acknowledged).toBe(String(envelopes.length));
  });

  it('applies a delta on its base and drops links that lost an endpoint', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const snapshot = transaction(1, '5', null, [
      { kind: 'put_node', node: node(1) },
      { kind: 'put_node', node: node(2) },
      { kind: 'put_link', link: { id: { a: id(1), b: id(2) }, drawn: true, facets: [] } },
    ]);
    snapshot.forEach((envelope) => assembler.apply(envelope));
    const delta = transaction(snapshot.length + 1, '6', '5', [{ kind: 'remove_node', id: id(2) }]);
    delta.forEach((envelope) => assembler.apply(envelope));
    expect(assembler.current.revision).toBe('6');
    expect([...assembler.current.nodes.keys()]).toEqual([nodeKey(id(1))]);
    expect(assembler.current.links.size).toBe(0);
  });

  it('asks for a resync on a gap, a wrong base or a short transaction', () => {
    const gap = new GraphAssembler(emptyGraph(session));
    expect(gap.apply(transaction(2, '5', null, [])[0]!).kind).toBe('resync');

    const base = new GraphAssembler(emptyGraph(session));
    expect(base.apply(transaction(1, '6', '5', [])[0]!)).toEqual({
      kind: 'resync',
      reason: 'base',
    });

    const short = new GraphAssembler(emptyGraph(session));
    const envelopes = transaction(1, '5', null, [{ kind: 'put_node', node: node(1) }]);
    short.apply(envelopes[0]!);
    const end = { ...envelopes[2]!, sequence: '2' };
    expect(short.apply(end)).toEqual({ kind: 'resync', reason: 'count' });
    expect(short.current.nodes.size).toBe(0);
  });

  it('previews a first snapshot once its nodes and positions are in, then commits it whole', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const put = (n: number): GraphItem => ({
      kind: 'position',
      id: id(n),
      position: at(n, n),
      expected_pin_revision: '0',
    });
    const link = (a: number, b: number): GraphItem => ({
      kind: 'put_link',
      link: { id: { a: id(a), b: id(b) }, drawn: true, facets: [] },
    });
    const envelopes = transaction(1, '5', null, [
      { kind: 'put_node', node: node(1) },
      { kind: 'put_node', node: node(2) },
      { kind: 'put_node', node: node(3) },
      put(1),
      put(2),
      put(3),
      link(1, 2),
      link(2, 3),
    ]);
    // begin, three nodes and three positions: part of the layout must not be drawn.
    for (const envelope of envelopes.slice(0, 7)) assembler.apply(envelope);
    expect(assembler.preview()).toBeUndefined();

    assembler.apply(envelopes[7]!);
    const first = assembler.preview();
    expect(first?.revision).toBeNull();
    expect(first?.provisional).toEqual({ received: 7, expected: 8 });
    expect(first?.nodes.size).toBe(3);
    expect(first?.positions.size).toBe(3);
    expect(first?.links.size).toBe(1);
    expect(assembler.preview()).toBeUndefined();
    expect(assembler.current.nodes.size).toBe(0);

    assembler.apply(envelopes[8]!);
    expect(assembler.preview()?.links.size).toBe(2);
    expect(assembler.apply(envelopes[9]!).kind).toBe('committed');
    expect(assembler.current.provisional).toBeUndefined();
    expect(assembler.current.revision).toBe('5');
    expect(assembler.preview()).toBeUndefined();
  });

  it('does not preview a delta or a snapshot replacing a committed graph', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const link: GraphItem = {
      kind: 'put_link',
      link: { id: { a: id(1), b: id(2) }, drawn: true, facets: [] },
    };
    const snapshot = transaction(1, '5', null, [
      { kind: 'put_node', node: node(1) },
      { kind: 'put_node', node: node(2) },
      link,
    ]);
    snapshot.forEach((envelope) => assembler.apply(envelope));
    const delta = transaction(snapshot.length + 1, '6', '5', [link, link]);
    assembler.apply(delta[0]!);
    assembler.apply(delta[1]!);
    expect(assembler.preview()).toBeUndefined();
    assembler.apply(delta[2]!);
    expect(assembler.apply(delta[3]!).kind).toBe('committed');

    const again = transaction(snapshot.length + delta.length + 1, '7', null, [
      { kind: 'put_node', node: node(1) },
      link,
      link,
    ]);
    again.slice(0, 3).forEach((envelope) => assembler.apply(envelope));
    expect(assembler.preview()).toBeUndefined();
    expect(assembler.current.revision).toBe('6');
  });

  it('keeps the pin notice of the last committed transaction, from its begin', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const notice = '无法读取已保存的位置。当前画布使用自动布局。';
    const withNotice = (envelopes: GraphEnvelope[], text: string | null) =>
      envelopes.map((envelope) =>
        envelope.payload.kind === 'begin'
          ? { ...envelope, payload: { ...envelope.payload, positions_unavailable: text } }
          : envelope,
      );
    const snapshot = withNotice(
      transaction(1, '5', null, [
        { kind: 'put_node', node: node(1) },
        { kind: 'put_node', node: node(2) },
        { kind: 'put_link', link: { id: { a: id(1), b: id(2) }, drawn: true, facets: [] } },
      ]),
      notice,
    );
    // begin and the three items, one per chunk: a preview says it too, before the end.
    snapshot.slice(0, 4).forEach((envelope) => assembler.apply(envelope));
    expect(assembler.preview()?.positionsUnavailable).toBe(notice);
    expect(assembler.current.positionsUnavailable).toBeUndefined();
    snapshot.slice(4).forEach((envelope) => assembler.apply(envelope));
    expect(assembler.current.positionsUnavailable).toBe(notice);

    // Core sends a delta with no items when only the pin file's health changed.
    const repaired = withNotice(transaction(snapshot.length + 1, '6', '5', []), null);
    repaired.forEach((envelope) => assembler.apply(envelope));
    expect(assembler.current.revision).toBe('6');
    expect(assembler.current.positionsUnavailable).toBeUndefined();
  });

  it('rejects envelopes from another session', () => {
    const assembler = new GraphAssembler(emptyGraph(session));
    const [begin] = transaction(1, '5', null, []);
    expect(assembler.apply({ ...begin!, session: { ...session, scope_epoch: '2' } })).toEqual({
      kind: 'resync',
      reason: 'session',
    });
  });
});
