import type { ReactNode } from 'react';
import type { WorkspaceId } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import type { useMemory } from '../memory-settings/useMemory';
import { Stone } from '../ui/Stone';
import type { GraphState } from './graph-store';
import type { Scene } from './scene';

export type Loaded<T> = { readonly key: string; readonly value?: T; readonly error?: string };

export interface InspectorProps {
  readonly scene: Scene;
  readonly state: GraphState | undefined;
  readonly memory: ReturnType<typeof useMemory>;
  readonly busy: boolean;
  readonly failure: (cause: unknown, fallback: string) => string;
  readonly onClose: () => void;
  readonly onSelect: (node: number) => void;
  readonly onEnterProject: (workspace: WorkspaceId, title: string) => void;
  readonly onLinkFrom: (node: number) => void;
  readonly onFix: (node: number, fixed: boolean) => void;
  readonly onPutBack: (node: number) => void;
  readonly onForget: (node: number) => void;
  readonly onHide: (link: number) => void;
  readonly onRemoveLink: (link: number) => void;
  readonly onRefresh: () => void;
}

/** The card over the canvas for what is selected: its title, a line with its buttons, the rest. */
export function InspectorCard({
  label,
  title,
  about,
  actions,
  onClose,
  children,
}: {
  label: string;
  title: string;
  about: ReactNode;
  actions?: ReactNode;
  onClose: () => void;
  children?: ReactNode;
}) {
  return (
    <aside className="memory-inspector memory-card" aria-label={label}>
      <header>
        <h4 title={title}>{title}</h4>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label="关闭详情"
          title="关闭"
          onClick={onClose}
        >
          <AppIcon name="close" />
        </button>
      </header>
      <div className="memory-inspector-bar">
        <span>{about}</span>
        {actions}
      </div>
      <div className="memory-inspector-body">{children}</div>
    </aside>
  );
}

/** Shown only when the answer takes long enough to notice. */
export const Waiting = () => <p className="memory-hint memory-waiting">正在读取…</p>;

/** Fixing a memory or a project where it is, and putting a moved one back. */
export function PlaceActions({
  scene,
  node: index,
  busy,
  onFix,
  onPutBack,
}: Pick<InspectorProps, 'scene' | 'busy' | 'onFix' | 'onPutBack'> & { readonly node: number }) {
  const { placed, fixed } = scene.nodes[index]!;
  return (
    <>
      <Stone
        label="固定位置"
        tip={fixed ? '取消固定' : '固定位置'}
        side="below"
        aria-pressed={fixed}
        disabled={busy}
        onClick={() => onFix(index, !fixed)}
      >
        <AppIcon name="pin" />
      </Stone>
      {placed ? (
        <Stone label="放回自动位置" side="below" disabled={busy} onClick={() => onPutBack(index)}>
          <AppIcon name="home" />
        </Stone>
      ) : null}
    </>
  );
}
