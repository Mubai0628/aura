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
  readonly transaction: string;
  readonly base: string | null;
  readonly expected: number;
  readonly pending: boolean;
  readonly positionsUnavailable: string | undefined;
  readonly items: GraphItem[];
  /** Whether a link has arrived; Core sends nodes, then positions, then links by tier. */
  linked: boolean;
  /** Items already shown in a preview. */
  previewed: number;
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
  private sequence = 0n;

  constructor(private state: GraphState) {}

  get current(): GraphState {
    return this.state;
  }

  /** Last envelope sequence received in order; sent back as the acknowledgement. */
  get acknowledged(): string {
    return this.sequence.toString();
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
      this.staging = {
        transaction: envelope.transaction_id,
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
    if (!staging || staging.transaction !== envelope.transaction_id) {
      return { kind: 'resync', reason: 'transaction' };
    }
    if (payload.kind === 'chunk') {
      staging.items.push(...payload.items);
      if (staging.items.length > staging.expected) return { kind: 'resync', reason: 'count' };
      staging.linked ||= payload.items.some((item) => item.kind === 'put_link');
      return { kind: 'staged' };
    }
    this.staging = undefined;
    if (payload.item_count !== staging.expected || staging.items.length !== staging.expected) {
      return { kind: 'resync', reason: 'count' };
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
    staging.previewed = staging.items.length;
    const nodes = new Map<string, GraphNode>();
    const links = new Map<string, GraphLink>();
    const positions = new Map<string, GraphPosition>();
    applyItems(staging.items, nodes, links, positions);
    return {
      ...this.state,
      nodes,
      links,
      positions,
      pending: true,
      provisional: { received: staging.items.length, expected: staging.expected },
      ...pinNotice(staging),
    };
  }
}

const pinNotice = (staging: Staging) =>
  staging.positionsUnavailable ? { positionsUnavailable: staging.positionsUnavailable } : {};

function commit(state: GraphState, staging: Staging, envelope: GraphEnvelope): GraphState {
  const snapshot = staging.base === null;
  const nodes = snapshot ? new Map<string, GraphNode>() : new Map(state.nodes);
  const links = snapshot ? new Map<string, GraphLink>() : new Map(state.links);
  const positions = snapshot ? new Map<string, GraphPosition>() : new Map(state.positions);
  applyItems(staging.items, nodes, links, positions);
  return {
    session: state.session,
    revision: envelope.graph_revision,
    layoutRevision: envelope.layout_revision,
    nodes,
    links,
    positions,
    pending: staging.pending,
    version: state.version + 1,
    ...pinNotice(staging),
  };
}

function applyItems(
  items: readonly GraphItem[],
  nodes: Map<string, GraphNode>,
  links: Map<string, GraphLink>,
  positions: Map<string, GraphPosition>,
): void {
  for (const item of items) {
    switch (item.kind) {
      case 'put_node':
        nodes.set(nodeKey(item.node.id), item.node);
        break;
      case 'remove_node': {
        const key = nodeKey(item.id);
        nodes.delete(key);
        positions.delete(key);
        break;
      }
      case 'put_link':
        links.set(linkKey(item.link.id), item.link);
        break;
      case 'remove_link':
        links.delete(linkKey(item.id));
        break;
      case 'position':
        positions.set(nodeKey(item.id), item.position);
        break;
    }
  }
  for (const [key, link] of links) {
    if (!nodes.has(nodeKey(link.id.a)) || !nodes.has(nodeKey(link.id.b))) links.delete(key);
  }
}
