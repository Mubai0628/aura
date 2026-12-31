import type { GraphNode, GraphNodeId } from '@aura/contracts/generated';
import { nodeKey, withoutNodes, type GraphState } from './graph-store';

export type CanvasInput = 'press' | 'release' | 'wheel';

const WHEEL_IDLE_MS = 140;

/** Keep only the newest committed layout while the pointer controls the scene.
 * A withdrawal also masks the superseded content of a late in-flight pull. */
export class GraphDisplay {
  private current: GraphState | undefined;
  private queued: GraphState | undefined;
  private held = false;
  private wheel: ReturnType<typeof setTimeout> | undefined;
  private readonly forgotten = new Map<string, GraphNode['content_hash']>();

  constructor(
    private readonly paint: (state: GraphState) => void,
    private readonly wake: () => void,
  ) {}

  get busy() {
    return this.held || this.wheel !== undefined;
  }

  input(kind: CanvasInput) {
    const before = this.busy;
    if (kind === 'wheel') {
      clearTimeout(this.wheel);
      this.wheel = setTimeout(() => {
        this.wheel = undefined;
        this.flush();
      }, WHEEL_IDLE_MS);
    } else {
      this.held = kind === 'press';
    }
    if (!before && this.busy) this.wake();
    if (before && !this.busy) this.flush();
  }

  private flush() {
    if (this.busy) return;
    if (this.queued) this.show(this.queued);
    this.wake();
  }

  private show(state: GraphState) {
    this.queued = undefined;
    this.current = state;
    this.paint(state);
  }

  forget(node: GraphNode) {
    this.forgotten.set(nodeKey(node.id), node.content_hash);
    this.withdraw([node.id]);
  }

  restored(id: GraphNodeId) {
    // Undo may restore the very same content before a removal delta was published.
    this.forgotten.delete(nodeKey(id));
  }

  withdraw(ids: readonly GraphNodeId[]) {
    if (!ids.length) return;
    if (this.queued) this.queued = withoutNodes(this.queued, ids);
    if (!this.current) return;
    const masked = withoutNodes(this.current, ids);
    if (masked !== this.current) {
      this.current = masked;
      this.paint(masked);
    }
  }

  accept(state: GraphState) {
    const blocked: GraphNodeId[] = [];
    for (const [key, prior] of this.forgotten) {
      const next = state.nodes.get(key);
      if (next && next.content_hash === prior) blocked.push(next.id);
      else if (state.revision !== null) this.forgotten.delete(key);
    }
    const next = withoutNodes(state, blocked);
    if (this.current && this.busy && !next.removed && !next.positionsUnavailable) {
      this.queued = next;
    } else {
      this.show(next);
    }
  }

  resync(revoked: boolean) {
    this.queued = undefined;
    if (revoked) this.current = undefined;
  }

  dispose() {
    clearTimeout(this.wheel);
    this.queued = undefined;
  }
}
