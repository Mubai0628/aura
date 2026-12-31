import type {
  GraphEnvelope,
  GraphItem,
  GraphLink,
  GraphLinkId,
  GraphNode,
  GraphNodeId,
  GraphPosition,
  GraphSession,
} from '@aura/contracts/generated';

export function nodeKey(id: GraphNodeId): string {
  switch (id.kind) {
    case 'global':
      return `g:${id.memory_id}`;
    case 'project':
      return `p:${id.workspace_id}:${id.memory_id}`;
    case 'workspace':
      return `w:${id.workspace_id}`;
  }
}

export function linkKey(id: GraphLinkId): string {
  const a = nodeKey(id.a);
  const b = nodeKey(id.b);
  return a < b ? `${a}|${b}` : `${b}|${a}`;
}

export interface GraphState {
  readonly session: GraphSession;
  /** Committed graph revision; deltas must name it as their base. */
  readonly revision: string | null;
  readonly layoutRevision: string | null;
  readonly nodes: ReadonlyMap<string, GraphNode>;
  readonly links: ReadonlyMap<string, GraphLink>;
  readonly positions: ReadonlyMap<string, GraphPosition>;
  readonly pending: boolean;
  /** Increments on every committed transaction so views can memoize on it. */
  readonly version: number;
  /** A removed endpoint must leave both the drawing and hit targets immediately. */
  readonly removed?: boolean;
  /**
   * Set on a preview of a first snapshot still arriving: what has come so far, out of how
   * many items. A preview has no revision, so edits wait for the committed state.
   */
  readonly provisional?: { readonly received: number; readonly expected: number };
  /**
   * Core's notice that saved pins cannot be read: every note is still drawn in the automatic
   * layout, and pinning is refused until the file is repaired. Each transaction restates it.
   */
  readonly positionsUnavailable?: string;
}

interface Staging {
  readonly begin: GraphEnvelope;
  readonly base: string | null;
  readonly expected: number;
  readonly pending: boolean;
  readonly positionsUnavailable: string | undefined;
  readonly items: GraphItem[];
  /** Whether a link has arrived; Core sends nodes, then positions, then links by tier. */
  linked: boolean;
  /** Items already shown in a preview. */
  previewed: number;
  preview?: GraphState;
}

function sameView(first: GraphEnvelope, next: GraphEnvelope) {
  return (
    (first.view_id ?? null) === (next.view_id ?? null) &&
    first.graph_generation === next.graph_generation &&
    first.layout_generation === next.layout_generation &&
    first.snapshot_id === next.snapshot_id
  );
}

function inOrder(previous: string | null, next: string, snapshot: boolean) {
  if (previous === null) return true;
  const advance = BigInt(next) - BigInt(previous);
  return advance >= 0n && (snapshot || advance <= 1n);
}

export type ApplyOutcome =
  | { kind: 'staged' }
  | { kind: 'committed'; state: GraphState }
  | { kind: 'resync'; reason: string };

export function emptyGraph(session: GraphSession): GraphState {
  return {
    session,
    revision: null,
    layoutRevision: null,
    nodes: new Map(),
    links: new Map(),
    positions: new Map(),
    pending: true,
    version: 0,
  };
}

/**
 * Collects one transaction's envelopes and swaps the whole result in at its end,
 * so a view never shows half a snapshot or half a delta.
 */
export class GraphAssembler {
  private staging: Staging | undefined;
  private origin: GraphEnvelope | undefined;
  private removed: GraphNodeId[] = [];
  private sequence = 0n;

  constructor(private state: GraphState) {}

  get current(): GraphState {
    return this.state;
  }

  /** Last envelope sequence received in order; sent back as the acknowledgement. */
  get acknowledged(): string {
    return this.sequence.toString();
  }

  /** Withdrawal is visible even when the replacement links need more chunks. */
  withdrawals(): GraphNodeId[] {
    const removed = this.removed;
    this.removed = [];
    return removed;
  }

  apply(envelope: GraphEnvelope): ApplyOutcome {
    const session = this.state.session;
    if (
      envelope.session.subscription_id !== session.subscription_id ||
      envelope.session.scope_epoch !== session.scope_epoch
    ) {
      return { kind: 'resync', reason: 'session' };
    }
    const sequence = BigInt(envelope.sequence);
    if (sequence !== this.sequence + 1n) return { kind: 'resync', reason: 'sequence' };
    this.sequence = sequence;
    const payload = envelope.payload;
    if (payload.kind === 'begin') {
      if (this.staging) return { kind: 'resync', reason: 'nested' };
      const base = envelope.base_graph_revision ?? null;
      if (base !== null && base !== this.state.revision) {
        return { kind: 'resync', reason: 'base' };
      }
      if (this.origin && !sameView(this.origin, envelope)) {
        return { kind: 'resync', reason: 'view' };
      }
      if (
        !inOrder(this.state.revision, envelope.graph_revision, base === null) ||
        !inOrder(this.state.layoutRevision, envelope.layout_revision, base === null)
      ) {
        return { kind: 'resync', reason: 'revision' };
      }
      this.origin ??= envelope;
      this.staging = {
        begin: envelope,
        base,
        expected: payload.item_count,
        pending: payload.pending,
        positionsUnavailable: payload.positions_unavailable ?? undefined,
        items: [],
        linked: false,
        previewed: 0,
      };
      return { kind: 'staged' };
    }
    const staging = this.staging;
    if (
      !staging ||
      staging.begin.transaction_id !== envelope.transaction_id ||
      !sameView(staging.begin, envelope) ||
      staging.base !== (envelope.base_graph_revision ?? null) ||
      staging.begin.graph_revision !== envelope.graph_revision ||
      staging.begin.layout_revision !== envelope.layout_revision
    ) {
      return { kind: 'resync', reason: 'transaction' };
    }
    if (payload.kind === 'chunk') {
      staging.items.push(...payload.items);
      for (const item of payload.items) if (item.kind === 'remove_node') this.removed.push(item.id);
      if (staging.items.length > staging.expected) return { kind: 'resync', reason: 'count' };
      staging.linked ||= payload.items.some((item) => item.kind === 'put_link');
      return { kind: 'staged' };
    }
    this.staging = undefined;
    this.removed = [];
    if (payload.item_count !== staging.expected || staging.items.length !== staging.expected) {
      return { kind: 'resync', reason: 'count' };
    }
    if (
      this.state.revision === envelope.graph_revision &&
      this.state.layoutRevision === envelope.layout_revision
    ) {
      return { kind: 'staged' };
    }
    if (
      staging.base !== null &&
      staging.items.some(
        (item) =>
          item.kind === 'position' &&
          this.state.positions.get(nodeKey(item.id))?.pin_revision !== undefined &&
          this.state.positions.get(nodeKey(item.id))?.pin_revision !== item.expected_pin_revision,
      )
    ) {
      return { kind: 'resync', reason: 'pin' };
    }
    this.state = commit(this.state, staging, envelope);
    return { kind: 'committed', state: this.state };
  }

  /**
   * A provisional view of the first snapshot while it is still arriving, so a large Vault
   * draws before its last links come (N12-16). Only once every node and position is in, as
   * marked by the first link, so the canvas is not fitted to part of the layout; undefined
   * when there is nothing new to show. The committed state still replaces it whole.
   */
  preview(): GraphState | undefined {
    const staging = this.staging;
    if (!staging || staging.base !== null || this.state.revision !== null) return undefined;
    if (!staging.linked || staging.previewed === staging.items.length) return undefined;
    const layers = applyItems(
      staging.preview ?? this.state,
      staging.items.slice(staging.previewed),
    );
    staging.previewed = staging.items.length;
    staging.preview = {
      ...this.state,
      ...layers,
      pending: true,
      provisional: { received: staging.items.length, expected: staging.expected },
      ...pinNotice(staging),
    };
    return staging.preview;
  }
}

const pinNotice = (staging: Staging) =>
  staging.positionsUnavailable ? { positionsUnavailable: staging.positionsUnavailable } : {};

export function withoutNodes(state: GraphState, ids: readonly GraphNodeId[]): GraphState {
  if (!ids.some((id) => state.nodes.has(nodeKey(id)))) return state;
  const changes = ids.map((id): GraphItem => ({ kind: 'remove_node', id }));
  return { ...state, ...applyItems(state, changes), version: state.version + 1 };
}

function commit(state: GraphState, staging: Staging, envelope: GraphEnvelope): GraphState {
  const base = staging.preview ?? (staging.base === null ? emptyGraph(state.session) : state);
  const items = staging.previewed ? staging.items.slice(staging.previewed) : staging.items;
  return {
    session: state.session,
    revision: envelope.graph_revision,
    layoutRevision: envelope.layout_revision,
    ...applyItems(base, items),
    pending: staging.pending,
    version: state.version + 1,
    ...pinNotice(staging),
  };
}

function applyItems(state: GraphState, items: readonly GraphItem[]) {
  let nodes: Map<string, GraphNode> | undefined;
  let links: Map<string, GraphLink> | undefined;
  let positions: Map<string, GraphPosition> | undefined;
  let removed = false;
  for (const item of items) {
    switch (item.kind) {
      case 'put_node':
        (nodes ??= new Map(state.nodes)).set(nodeKey(item.node.id), item.node);
        break;
      case 'remove_node': {
        const key = nodeKey(item.id);
        (nodes ??= new Map(state.nodes)).delete(key);
        (positions ??= new Map(state.positions)).delete(key);
        removed = true;
        break;
      }
      case 'put_link':
        (links ??= new Map(state.links)).set(linkKey(item.link.id), item.link);
        break;
      case 'remove_link':
        (links ??= new Map(state.links)).delete(linkKey(item.id));
        break;
      case 'position':
        (positions ??= new Map(state.positions)).set(nodeKey(item.id), item.position);
        break;
    }
  }
  const current = nodes ?? state.nodes;
  if (removed) {
    for (const [key, link] of links ?? state.links) {
      if (!current.has(nodeKey(link.id.a)) || !current.has(nodeKey(link.id.b))) {
        (links ??= new Map(state.links)).delete(key);
      }
    }
  } else if (links) {
    for (const item of items) {
      if (item.kind !== 'put_link') continue;
      const { id } = item.link;
      if (!current.has(nodeKey(id.a)) || !current.has(nodeKey(id.b))) links.delete(linkKey(id));
    }
  }
  return {
    nodes: current,
    links: links ?? state.links,
    positions: positions ?? state.positions,
    removed,
  };
}
