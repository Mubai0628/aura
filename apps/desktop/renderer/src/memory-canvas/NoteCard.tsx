import { useEffect, useRef, useState } from 'react';
import type { GraphDetails } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { MarkdownBody } from '../markdown-body';
import { NoteFields, StandingToggle } from '../memory-settings/MemoryNoteDetails';
import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { noteAbout, weightReasons } from './canvas-words';
import { InspectorCard, PlaceActions, Waiting, type InspectorProps } from './inspector';
import { Neighbours } from './Neighbours';

const STANDING_SYNC_TIMEOUT_MS = 2_500;

interface NoteLoaded {
  readonly nodeKey: string;
  readonly key: string;
  readonly value?: GraphDetails;
  readonly error?: string;
}

interface StandingOp {
  readonly nodeKey: string;
  readonly target: boolean;
  readonly expectedHash?: string;
  readonly phase: 'saving' | 'syncing';
}

/** The note's text without the heading that repeats its title. */
function bodyOf(body: string, title: string): string {
  const heading = /^\s*#\s+(.*)(?:\r?\n|$)/u.exec(body);
  return heading?.[1]?.trim() === title.trim() ? body.slice(heading[0].length) : body;
}

export function NoteCard(props: InspectorProps & { node: number }) {
  const { scene, state, memory, node: index, failure, onRefresh } = props;
  const entry = scene.nodes[index]!;
  const node = entry.node;
  const hash = node.content_hash ?? '';
  const key = `${entry.key}|${hash}`;
  const [details, setDetails] = useState<NoteLoaded>();
  const [detailTick, setDetailTick] = useState(0);
  const [standingOp, setStandingOp] = useState<StandingOp>();
  const [standingError, setStandingError] = useState<string>();
  const [settledStanding, setSettledStanding] = useState<{ key: string; value: boolean }>();
  const standingInFlight = useRef(false);
  const mountedRef = useRef(true);
  const activeNodeKeyRef = useRef(entry.key);
  const session = state?.session;
  const revision = state?.revision;

  useEffect(() => {
    mountedRef.current = true;
    activeNodeKeyRef.current = entry.key;
    return () => {
      mountedRef.current = false;
      standingInFlight.current = false;
    };
  }, [entry.key]);

  useEffect(() => {
    if (!session || !revision) return;
    let disposed = false;
    memory
      .call('memory.canvas.details', { session, graph_revision: revision, node: node.id })
      .then((value) => {
        if (!disposed) {
          setDetails({ nodeKey: entry.key, key: `${entry.key}|${value.note.hash}`, value });
        }
      })
      .catch((cause: unknown) => {
        if (disposed) return;
        setDetails((prev) => {
          if (prev?.nodeKey === entry.key && prev.value) {
            onRefresh();
            return prev;
          }
          return {
            nodeKey: entry.key,
            key,
            error: failure(cause, '这条记忆读取失败，请刷新后重试。'),
          };
        });
      });
    return () => {
      disposed = true;
    };
    // Details follow the note's content, not every graph revision.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, session?.subscription_id, detailTick]);

  const standingSynced =
    standingOp?.phase === 'syncing' &&
    standingOp.nodeKey === entry.key &&
    node.standing === standingOp.target &&
    (!standingOp.expectedHash || node.content_hash === standingOp.expectedHash);

  useEffect(() => {
    if (!standingOp || standingOp.phase !== 'syncing' || standingOp.nodeKey !== entry.key) {
      return;
    }
    if (standingSynced) {
      standingInFlight.current = false;
      return;
    }
    const timer = setTimeout(() => {
      if (!mountedRef.current || activeNodeKeyRef.current !== entry.key) return;
      standingInFlight.current = false;
      setStandingOp(undefined);
      setDetailTick((tick) => tick + 1);
      onRefresh();
    }, STANDING_SYNC_TIMEOUT_MS);
    return () => clearTimeout(timer);
  }, [standingOp, standingSynced, entry.key, onRefresh]);

  const current = details?.nodeKey === entry.key ? details : undefined;
  const note = current?.value?.note;
  const standingBusy = standingOp?.nodeKey === entry.key && !standingSynced;
  const shownStanding = standingBusy
    ? standingOp.target
    : settledStanding?.key === key
      ? settledStanding.value
      : node.standing;

  const toggle = async (enabled: boolean) => {
    if (standingInFlight.current || standingBusy) return;
    const read = current?.value;
    if (!read) return;
    const targetNodeKey = entry.key;
    standingInFlight.current = true;
    setStandingError(undefined);
    setStandingOp({ nodeKey: targetNodeKey, target: enabled, phase: 'saving' });
    try {
      const updated = await memory.call('memory.vault.standing.set', {
        vault:
          read.vault.kind === 'global'
            ? { scope: 'global', workspace_id: null }
            : { scope: 'project', workspace_id: read.vault.workspace_id },
        id: read.note.note.metadata.id,
        expected_hash: read.note.hash,
        enabled,
      });
      if (!mountedRef.current || activeNodeKeyRef.current !== targetNodeKey) {
        onRefresh();
        return;
      }
      const nextHash =
        updated && typeof updated.hash === 'string' && updated.hash ? updated.hash : undefined;
      const nextEnabled = typeof updated?.enabled === 'boolean' ? updated.enabled : enabled;
      if (nextHash) {
        setDetails({
          nodeKey: targetNodeKey,
          key: `${targetNodeKey}|${nextHash}`,
          value: {
            ...read,
            note: {
              ...read.note,
              hash: nextHash,
            },
          },
        });
        setStandingOp({
          nodeKey: targetNodeKey,
          target: nextEnabled,
          expectedHash: nextHash,
          phase: 'syncing',
        });
      } else {
        setSettledStanding({ key, value: nextEnabled });
        standingInFlight.current = false;
        setStandingOp(undefined);
      }
      onRefresh();
    } catch (cause) {
      if (!mountedRef.current || activeNodeKeyRef.current !== targetNodeKey) {
        onRefresh();
        return;
      }
      standingInFlight.current = false;
      setStandingOp(undefined);
      setStandingError(failure(cause, '“常驻”没有改成，请刷新后重试。'));
      setDetailTick((tick) => tick + 1);
      onRefresh();
    }
  };
  const alert = standingError ?? current?.error;
  return (
    <InspectorCard
      label="记忆详情"
      title={node.title}
      about={noteAbout(node, note?.note.metadata.updated_at)}
      onClose={props.onClose}
      actions={
        <>
          <Stone
            label="连线到另一条记忆"
            tip="连线"
            side="below"
            disabled={props.busy || standingBusy}
            onClick={() => props.onLinkFrom(index)}
          >
            <ToolIcon name="link" size={16} />
          </Stone>
          <PlaceActions {...props} node={index} />
          <Stone
            label="遗忘这条记忆"
            tip="遗忘"
            side="below"
            tone="danger"
            disabled={props.busy || standingBusy}
            onClick={() => props.onForget(index)}
          >
            <AppIcon name="eraser" />
          </Stone>
        </>
      }
    >
      {node.tags?.length ? (
        <p className="memory-tags">
          {node.tags.map((tag) => (
            <span
              key={tag.id}
              className="memory-chip"
              title={tag.source === 'automatic' ? '自动标签' : undefined}
              data-automatic={tag.source === 'automatic' ? '' : undefined}
            >
              {tag.label}
            </span>
          ))}
        </p>
      ) : null}
      {alert ? <p role="alert">{alert}</p> : null}
      {note ? (
        <>
          <MarkdownBody className="memory-note-body" text={bodyOf(note.note.body, node.title)} />
          <StandingToggle
            entry={note}
            standing={shownStanding}
            busy={standingBusy}
            onStanding={(enabled) => void toggle(enabled)}
          />
        </>
      ) : !current ? (
        <Waiting />
      ) : null}
      <Neighbours scene={scene} node={index} onSelect={props.onSelect} />
      {note ? (
        <details className="memory-note-more">
          <summary>来源与权重</summary>
          <NoteFields
            entry={note}
            more={node.weight ? [['权重', weightReasons(node.weight).join('，')]] : []}
          />
        </details>
      ) : null}
    </InspectorCard>
  );
}
