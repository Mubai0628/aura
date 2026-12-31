import { useCallback, useEffect, useRef, useState } from 'react';
import type { GraphNode, GraphOpenRequest, MemoryForgetRequest } from '@aura/contracts/generated';
import type {
  MemoryMainCommand,
  MemoryMainParams,
  MemoryMainResult,
} from '../../../shared/memory-api';
import { userMessage } from '../agent-session/user-message';
import { codeOf, failureOf } from '../memory-settings/memory-words';
import { GraphAssembler, emptyGraph, type GraphState } from './graph-store';
import { GraphDisplay, type CanvasInput } from './graph-display';

export type MemoryCall = <C extends MemoryMainCommand>(
  command: C,
  params: MemoryMainParams[C],
) => Promise<MemoryMainResult[C]>;

/** Idle polling picks up deltas after writes and recomputation. */
const IDLE_PULL_MS = 1_200;
const PENDING_PULL_MS = 400;
const RETRY_MS = 3_000;
/** A first snapshot still arriving is redrawn at most this often (N12-16). */
const PREVIEW_MS = 250;

/** Core's answer when the chosen automatic tag no longer exists: asking again cannot help. */
export const TAG_EXPIRED = 'memory.canvas_tag_expired';

export interface MemoryGraph {
  readonly state: GraphState | undefined;
  /** True until the first snapshot of the current request has been committed. */
  readonly loading: boolean;
  readonly error: string | undefined;
  /** The filter's automatic tag, once Core said it expired; pulling stops until the filter changes. */
  readonly expiredTag?: string;
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const OPENING: MemoryGraph = { state: undefined, loading: true, error: undefined };

/** What one request has shown so far; another request starts from `OPENING`. */
type Shown = MemoryGraph & { readonly key: string };

/**
 * Opens a canvas session for `request` and keeps pulling envelopes. A changed request, a
 * resync answer or a broken transaction opens a fresh session; stale results are dropped.
 */
export function useMemoryGraph(
  call: MemoryCall | undefined,
  request: GraphOpenRequest | undefined,
): MemoryGraph & {
  readonly refresh: () => void;
  readonly interact: (kind: CanvasInput) => void;
  readonly withdraw: (node: GraphNode) => void;
  readonly restored: (request: MemoryForgetRequest) => void;
} {
  const [graph, setGraph] = useState<Shown>();
  const display = useRef<GraphDisplay | undefined>(undefined);
  const interact = useCallback((kind: CanvasInput) => display.current?.input(kind), []);
  const withdraw = useCallback((node: GraphNode) => display.current?.forget(node), []);
  const restored = useCallback(({ vault, id }: MemoryForgetRequest) => {
    if (vault.workspace_id) {
      display.current?.restored({
        kind: 'project',
        workspace_id: vault.workspace_id,
        memory_id: id,
      });
    } else if (vault.scope === 'global') {
      display.current?.restored({ kind: 'global', memory_id: id });
    }
  }, []);
  const asked = useRef(false);
  const wake = useRef<(() => void) | undefined>(undefined);
  /** Pulls what an edit changed now rather than after the idle wait. */
  const refresh = useCallback(() => {
    asked.current = true;
    wake.current?.();
  }, []);
  const key = request ? JSON.stringify(request) : undefined;
  useEffect(() => {
    if (!call || !key) return;
    const opened = JSON.parse(key) as GraphOpenRequest;
    let disposed = false;
    const show = (next: MemoryGraph) => setGraph({ ...next, key });
    const presentation = new GraphDisplay(
      (state) => show({ state, loading: state.revision === null, error: undefined }),
      refresh,
    );
    display.current = presentation;
    const run = async () => {
      let assembler: GraphAssembler | undefined;
      // Previews stand in only until this request's first commit; a later resync keeps the
      // committed graph on screen until its replacement commits.
      let committed = false;
      let previewAt = Number.NEGATIVE_INFINITY;
      while (!disposed) {
        try {
          if (!assembler) {
            const session = await call('memory.canvas.open', opened);
            if (disposed) return;
            assembler = new GraphAssembler(emptyGraph(session));
          }
          const current = assembler.current;
          const pull = await call('memory.canvas.pull', {
            session: current.session,
            acknowledge_through: assembler.acknowledged,
            base_graph_revision: current.revision,
            ...(presentation.busy ? { interacting: true } : {}),
          });
          if (disposed) return;
          if (pull.resync) {
            const revoked = pull.resync === 'scope_changed';
            presentation.resync(revoked);
            if (revoked) {
              committed = false;
              show(OPENING);
            }
            assembler = undefined;
            continue;
          }
          let broken = false;
          for (const envelope of pull.envelopes) {
            const outcome = assembler.apply(envelope);
            if (outcome.kind === 'resync') {
              broken = true;
              break;
            }
            if (outcome.kind === 'committed') {
              committed = true;
              presentation.accept(outcome.state);
            }
          }
          if (broken) {
            presentation.resync(false);
            assembler = undefined;
            continue;
          }
          if (committed && pull.envelopes.length) presentation.withdraw(assembler.withdrawals());
          if (!committed && performance.now() - previewAt >= PREVIEW_MS) {
            const preview = assembler.preview();
            if (preview) {
              previewAt = performance.now();
              presentation.accept(preview);
            }
          }
          if (pull.envelopes.length === 0) {
            const woken = new Promise<void>((resolve) => (wake.current = resolve));
            const idle = wait(
              assembler.current.pending || presentation.busy ? PENDING_PULL_MS : IDLE_PULL_MS,
            );
            if (!asked.current) await Promise.race([woken, idle]);
            asked.current = false;
          }
        } catch (cause) {
          if (disposed) return;
          assembler = undefined;
          presentation.resync(false);
          const failure = failureOf(cause);
          const tag = opened.filter?.tag_id;
          if (codeOf(failure) === TAG_EXPIRED && tag) {
            show({
              state: undefined,
              loading: false,
              error:
                '这个自动标签已经过期：Aura 重新分组后它不在了。请清除标签筛选，再从当前的标签里选。',
              expiredTag: tag,
            });
            return;
          }
          const error = userMessage(failure, '记忆画布读取失败，稍后自动重试。');
          setGraph((previous) =>
            previous?.key === key ? { ...previous, error } : { ...OPENING, error, key },
          );
          await wait(RETRY_MS);
        }
      }
    };
    void run();
    return () => {
      disposed = true;
      presentation.dispose();
      display.current = undefined;
      wake.current?.();
      wake.current = undefined;
      asked.current = false;
    };
  }, [call, key, refresh]);
  return {
    ...(graph && graph.key === key ? graph : OPENING),
    refresh,
    interact,
    withdraw,
    restored,
  };
}
