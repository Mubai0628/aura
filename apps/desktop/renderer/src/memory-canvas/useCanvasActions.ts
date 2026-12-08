import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type {
  GraphLinkId,
  GraphNodeId,
  GraphPlace,
  GraphPosition,
  GraphVisibilityRequest,
  GraphWikiRequest,
  MemoryForgetUndo,
  MemoryForgottenNote,
  MemoryVaultRequest,
  WorkspaceId,
} from '@aura/contracts/generated';
import { nodeKey, type GraphState } from './graph-store';
import type { Drop } from './moves';
import type { Scene, SceneNode } from './scene';
import type { Point } from './stage';
import type { MemoryCall } from './useMemoryGraph';

type Undo =
  | { kind: 'visibility'; request: GraphVisibilityRequest; label: string }
  | { kind: 'wiki'; request: GraphWikiRequest; label: string }
  | { kind: 'forget'; undo: MemoryForgetUndo; label: string }
  | { kind: 'place'; places: readonly Placing[]; label: string };

/** Where a memory goes; its automatic place when `at` is left out. */
interface Placing {
  readonly key: string;
  readonly at: Point | undefined;
  readonly fixed: boolean;
}

const UNDO_LIMIT = 32;

/** What can be undone stays so when the page is left and opened again. */
let undoable: readonly Undo[] = [];

export function forgetUndoForTests(): void {
  undoable = [];
}

/** The Vault a canvas note lives in; project circles have none. */
export function vaultOf(id: GraphNodeId): MemoryVaultRequest | undefined {
  switch (id.kind) {
    case 'global':
      return { scope: 'global', workspace_id: null };
    case 'project':
      return { scope: 'project', workspace_id: id.workspace_id };
    case 'workspace':
      return undefined;
  }
}

/** Mirrors Core: within one Vault the first-selected note owns the link line. */
export function wikiOwner(
  from: GraphNodeId,
  to: GraphNodeId,
  policy: 'project' | 'global',
): GraphNodeId {
  const pair =
    from.kind === 'global' && to.kind === 'project'
      ? { global: from, project: to }
      : from.kind === 'project' && to.kind === 'global'
        ? { global: to, project: from }
        : undefined;
  if (!pair) return from;
  return policy === 'global' ? pair.global : pair.project;
}

/** Mirrors Core: the Vault whose control file holds a pair's hidden state. */
export function pairOwner(link: GraphLinkId): WorkspaceId | null {
  const { a, b } = link;
  if (a.kind === 'project') return a.workspace_id;
  if (b.kind === 'project') return b.workspace_id;
  return null;
}

export interface CanvasActions {
  readonly busy: boolean;
  readonly message: string | undefined;
  readonly error: string | undefined;
  readonly canUndo: boolean;
  /** Saves where a drag left memories; undefined when they were not saved. */
  place(drop: Drop): Promise<ReadonlyMap<string, GraphPosition> | undefined>;
  /** Fixes a memory where it is, so that no drag of another moves it, or lets it go again. */
  fix(node: number, fixed: boolean): Promise<void>;
  /** Puts a memory back where the automatic layout has it. */
  putBack(node: number): Promise<void>;
  link(from: number, to: number): Promise<void>;
  unlink(link: number): Promise<void>;
  hide(link: number): Promise<void>;
  /** Shows hidden lines again; answers which of them. */
  restore(links: readonly GraphLinkId[]): Promise<readonly GraphLinkId[]>;
  forget(node: number): Promise<void>;
  /** Brings forgotten notes back; answers which of them. */
  recall(
    vault: MemoryVaultRequest,
    notes: readonly MemoryForgottenNote[],
  ): Promise<readonly MemoryForgottenNote[]>;
  undo(): Promise<void>;
  dismiss(): void;
}

/**
 * Canvas edits: places, manual links (written as wikilinks), hidden lines and forgetting.
 * Each edit keeps the inverse request Core returned, so Ctrl+Z replays exactly that.
 */
export function useCanvasActions(
  call: MemoryCall | undefined,
  { state, refresh }: { readonly state: GraphState | undefined; readonly refresh: () => void },
  scene: Scene | undefined,
  ownerPolicy: 'project' | 'global',
  failure: (cause: unknown, fallback: string) => string,
): CanvasActions {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string>();
  const [error, setError] = useState<string>();
  const [undoDepth, setUndoDepth] = useState(undoable.length);
  const running = useRef<Promise<void> | undefined>(undefined);
  const noticeEpoch = useRef(0);
  const latest = useRef({ state, scene });
  useLayoutEffect(() => {
    latest.current = { state, scene };
  });
  // What Core last said of each memory's place, until a picture that has it arrives.
  const known = useRef(new Map<string, GraphPosition>());

  /** One edit at a time; one made meanwhile waits for its turn. */
  const run = useCallback(
    async (work: () => Promise<string | undefined>, fallback: string) => {
      if (!call) return;
      while (running.current) await running.current;
      const epoch = noticeEpoch.current;
      setBusy(true);
      setError(undefined);
      setMessage(undefined);
      running.current = (async () => {
        try {
          const message = await work();
          if (noticeEpoch.current === epoch) setMessage(message);
        } catch (cause) {
          if (noticeEpoch.current === epoch) setError(failure(cause, fallback));
        } finally {
          running.current = undefined;
          setBusy(false);
          refresh();
        }
      })();
      await running.current;
    },
    [call, failure, refresh],
  );

  /** One edit made to several things; what one of them refuses does not hold up the others. */
  const each = async <T>(
    things: readonly T[],
    work: (thing: T) => Promise<unknown>,
    said: (done: readonly T[]) => string,
    fallback: string,
  ): Promise<readonly T[]> => {
    const done: T[] = [];
    await run(async () => {
      const refused: unknown[] = [];
      for (const thing of things) {
        try {
          await work(thing);
          done.push(thing);
        } catch (cause) {
          refused.push(cause);
        }
      }
      if (refused.length) throw refused[0];
      return said(done);
    }, fallback);
    return done;
  };

  const remember = (undo: Undo) => {
    undoable = [...undoable.slice(-(UNDO_LIMIT - 1)), undo];
    setUndoDepth(undoable.length);
  };

  const placeOf = (target: SceneNode): Placing & { readonly revision: string } => {
    const { key, x, y, placed, fixed, pinRevision } = target;
    const said = known.current.get(key);
    const now =
      said && BigInt(said.pin_revision) > BigInt(pinRevision)
        ? said
        : { x, y, placed, fixed, pin_revision: pinRevision };
    const at = now.placed ? { x: now.x, y: now.y } : undefined;
    return { key, at, fixed: now.fixed, revision: now.pin_revision };
  };

  /**
   * Puts memories in their places, all of them or none; those that have left the picture are
   * passed over. `label` names the step for undoing it. Returns what Core made of it, or undefined
   * while the canvas is still being read.
   */
  const put = async (
    placings: (now: (key: string) => Placing | undefined) => readonly Placing[],
    label?: string,
  ) => {
    const { state, scene } = latest.current;
    if (!call || !state?.revision || !scene) return undefined;
    const find = (key: string) => scene.nodes[scene.index.get(key) ?? -1];
    const now = (key: string) => {
      const target = find(key);
      return target && placeOf(target);
    };
    const before: Placing[] = [];
    const places: GraphPlace[] = [];
    for (const { key, at, fixed } of placings(now)) {
      const target = find(key);
      if (!target) continue;
      const { revision, ...was } = placeOf(target);
      before.push(was);
      places.push({
        node: target.node.id,
        expected_pin_revision: revision,
        at: at ? { x: at.x, y: at.y } : null,
        fixed,
      });
    }
    const saved = new Map<string, GraphPosition>();
    const [first, ...rest] = places;
    if (!first) return saved;
    // Should Core refuse, the next picture says what is so.
    for (const { key } of before) known.current.delete(key);
    const result = await call('memory.canvas.place', {
      session: state.session,
      graph_revision: state.revision,
      places: [first, ...rest],
    });
    for (const { node, position } of result.places) {
      known.current.set(nodeKey(node), position);
      saved.set(nodeKey(node), position);
    }
    if (label) remember({ kind: 'place', places: before, label });
    return saved;
  };

  const node = (i: number): GraphNodeId | undefined => scene?.nodes[i]?.node.id;

  const wiki = useCallback(
    async (from: GraphNodeId, to: GraphNodeId, present: boolean) => {
      if (!call || !state?.revision) return '画布还在读取，稍后再试。';
      const owner = scene?.nodes[scene.index.get(nodeKey(wikiOwner(from, to, ownerPolicy))) ?? -1];
      const hash = owner?.node.content_hash;
      if (!hash) return '这条记忆还没有可写入的版本，刷新后再试。';
      const result = await call('memory.canvas.wiki', {
        session: state.session,
        graph_revision: state.revision,
        from,
        to,
        present,
        expected_hash: hash,
      });
      if (result.state !== 'applied') return '笔记在显示后被改过，已读取新版本；请确认后再连线。';
      if (result.undo)
        remember({ kind: 'wiki', request: result.undo, label: present ? '连线' : '删除连线' });
      return present ? '已连线，写进了笔记末尾的“相关：”行' : '已删除这条手动连线';
    },
    [call, state, scene, ownerPolicy],
  );

  return {
    busy,
    message,
    error,
    canUndo: undoDepth > 0,
    dismiss: () => {
      noticeEpoch.current++;
      setMessage(undefined);
      setError(undefined);
    },
    place: async (drop) => {
      let saved: ReadonlyMap<string, GraphPosition> | undefined;
      await run(async () => {
        saved = await put(
          (now) => [...drop].map(([key, at]) => ({ key, at, fixed: !!now(key)?.fixed })),
          '移动',
        );
        return saved ? undefined : '画布还在读取，位置没有保存；读完后再拖动。';
      }, '位置没有保存，请刷新后重试。');
      return saved;
    },
    fix: (i, fixed) =>
      run(
        async () => {
          const target = scene?.nodes[i];
          if (!target) return undefined;
          const saved = await put(
            (now) => [{ key: target.key, at: now(target.key)?.at ?? target, fixed }],
            fixed ? '固定' : '取消固定',
          );
          if (!saved) return '画布还在读取，稍后再试。';
          return fixed ? '已固定位置，拖动相连的记忆时它不动' : '已取消固定，它留在原处';
        },
        fixed ? '没有固定，请刷新后重试。' : '没有取消固定，请刷新后重试。',
      ),
    putBack: (i) =>
      run(async () => {
        const key = scene?.nodes[i]?.key;
        if (key === undefined) return undefined;
        const saved = await put(() => [{ key, at: undefined, fixed: false }], '放回');
        return saved ? '已放回自动位置' : '画布还在读取，稍后再试。';
      }, '没有放回自动位置，请刷新后重试。'),
    link: (from, to) =>
      run(async () => {
        const a = node(from);
        const b = node(to);
        if (!a || !b) return undefined;
        if (a.kind === 'workspace' || b.kind === 'workspace')
          return '项目圆不能连线，请进入项目后连到具体记忆。';
        return wiki(a, b, true);
      }, '没有连上，请刷新后重试。'),
    unlink: (i) =>
      run(async () => {
        const link = scene?.links[i];
        if (!link?.wikilink) return '只能删除手动连的线；Aura 算出的线可以隐藏。';
        const source = link.link.facets.find((f) => f.facet === 'wikilink')?.from ?? link.link.id.a;
        const other = nodeKey(source) === nodeKey(link.link.id.a) ? link.link.id.b : link.link.id.a;
        return wiki(source, other, false);
      }, '没有删除，请刷新后重试。'),
    hide: (i) =>
      run(async () => {
        const link = scene?.links[i];
        if (!call || !link?.automatic) return '只有 Aura 算出的线可以隐藏。';
        const request = { workspace_id: pairOwner(link.link.id), link: link.link.id, hidden: true };
        const result = await call('memory.canvas.visibility', request);
        if (result.undo) remember({ kind: 'visibility', request: result.undo, label: '隐藏' });
        return result.changed ? '已隐藏这条线，可在设置里恢复' : '这条线已经隐藏';
      }, '没有隐藏，请刷新后重试。'),
    restore: (links) =>
      each(
        links,
        async (link) =>
          call?.('memory.canvas.visibility', {
            workspace_id: pairOwner(link),
            link,
            hidden: false,
          }),
        (done) => `已恢复 ${done.length} 条线`,
        '有线没有恢复，请重试。',
      ),
    forget: (i) =>
      run(async () => {
        const target = scene?.nodes[i]?.node;
        const vault = target && vaultOf(target.id);
        if (!call || !target || !vault || target.id.kind === 'workspace') return undefined;
        if (!state?.revision) return '画布还在读取，稍后再试。';
        if (!target.content_hash) return '这条记忆还没有可写入的版本，刷新后再试。';
        const result = await call('memory.vault.forget', {
          vault,
          id: target.id.memory_id,
          expected_hash: target.content_hash,
        });
        remember({ kind: 'forget', undo: result.undo, label: '遗忘' });
        return `已遗忘“${target.title}”，可按 Ctrl+Z 撤销，或在设置的“遗忘记忆”里恢复`;
      }, '没有遗忘，请刷新后重试。'),
    recall: (vault, notes) =>
      each(
        notes,
        async (note) =>
          call?.('memory.vault.restore', { vault, id: note.id, expected_hash: note.hash }),
        (done) =>
          done.length === 1 ? `已恢复“${done[0]!.title}”` : `已恢复 ${done.length} 条记忆`,
        '有记忆没有恢复，请重新打开列表后重试。',
      ),
    undo: () =>
      run(async () => {
        const last = undoable.at(-1);
        if (!call || !last) return '没有可以撤销的操作';
        if (last.kind === 'visibility') {
          await call('memory.canvas.visibility', last.request);
        } else if (last.kind === 'forget') {
          await call(
            last.undo.action === 'restore' ? 'memory.vault.restore' : 'memory.vault.forget',
            last.undo.request,
          );
        } else if (last.kind === 'place') {
          if (!(await put(() => last.places))) return '画布还在读取，稍后再试。';
        } else {
          if (!state?.revision) return '画布还在读取，稍后再试。';
          const owner =
            scene?.nodes[
              scene.index.get(
                nodeKey(wikiOwner(last.request.from, last.request.to, ownerPolicy)),
              ) ?? -1
            ];
          await call('memory.canvas.wiki', {
            ...last.request,
            session: state.session,
            graph_revision: state.revision,
            expected_hash: owner?.node.content_hash ?? last.request.expected_hash,
          });
        }
        undoable = undoable.filter((undo) => undo !== last);
        setUndoDepth(undoable.length);
        return `已撤销${last.label}`;
      }, '没有撤销，请刷新后重试。'),
  };
}
