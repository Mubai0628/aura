import { useEffect, useState } from 'react';
import type { GraphDetails } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { MarkdownBody } from '../markdown-body';
import { NoteFields, StandingToggle } from '../memory-settings/MemoryNoteDetails';
import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { noteAbout, weightReasons } from './canvas-words';
import {
  InspectorCard,
  PlaceActions,
  Waiting,
  type InspectorProps,
  type Loaded,
} from './inspector';
import { Neighbours } from './Neighbours';

/** The note's text without the heading that repeats its title. */
function bodyOf(body: string, title: string): string {
  const heading = /^\s*#\s+(.*)(?:\r?\n|$)/u.exec(body);
  return heading?.[1]?.trim() === title.trim() ? body.slice(heading[0].length) : body;
}

export function NoteCard(props: InspectorProps & { node: number }) {
  const { scene, state, memory, node: index, failure } = props;
  const entry = scene.nodes[index]!;
  const node = entry.node;
  const hash = node.content_hash ?? '';
  const key = `${entry.key}|${hash}`;
  const [details, setDetails] = useState<Loaded<GraphDetails>>();
  const [standing, setStanding] = useState<{ key: string; value: boolean; busy: boolean }>();
  const session = state?.session;
  const revision = state?.revision;
  useEffect(() => {
    if (!session || !revision) return;
    let disposed = false;
    memory
      .call('memory.canvas.details', { session, graph_revision: revision, node: node.id })
      .then((value) => {
        if (!disposed) setDetails({ key, value });
      })
      .catch((cause: unknown) => {
        if (!disposed)
          setDetails({ key, error: failure(cause, '这条记忆读取失败，请刷新后重试。') });
      });
    return () => {
      disposed = true;
    };
    // Details follow the note's content, not every graph revision.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, session?.subscription_id]);
  const current = details?.key === key ? details : undefined;
  const note = current?.value?.note;
  const shownStanding = standing?.key === key ? standing.value : node.standing;
  const toggle = async (enabled: boolean) => {
    const read = current?.value;
    if (!read) return;
    setStanding({ key, value: enabled, busy: true });
    try {
      await memory.call('memory.vault.standing.set', {
        vault:
          read.vault.kind === 'global'
            ? { scope: 'global', workspace_id: null }
            : { scope: 'project', workspace_id: read.vault.workspace_id },
        id: read.note.note.metadata.id,
        expected_hash: read.note.hash,
        enabled,
      });
      setStanding({ key, value: enabled, busy: false });
    } catch (cause) {
      setStanding(undefined);
      setDetails({ key, value: read, error: failure(cause, '“常驻”没有改成，请刷新后重试。') });
    }
  };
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
            disabled={props.busy}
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
            disabled={props.busy}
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
      {current?.error ? <p role="alert">{current.error}</p> : null}
      {note ? (
        <>
          <MarkdownBody className="memory-note-body" text={bodyOf(note.note.body, node.title)} />
          <StandingToggle
            entry={note}
            standing={shownStanding}
            busy={standing?.key === key && standing.busy}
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
