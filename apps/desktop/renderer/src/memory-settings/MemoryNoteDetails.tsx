import type { MemoryRead } from '@aura/contracts/generated';
import type { ReactNode } from 'react';
import { dayTime } from '../ui/dates';
import { HintName } from '../ui/HintName';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { noteFieldLabel } from './memory-words';

const time = (at: string) => <time dateTime={at}>{dayTime(at)}</time>;

/** Where a note is, who wrote it, when, and how sure it is. */
export function NoteFields({
  entry: { path, note, provenance },
  unknown = [],
  more = [],
}: {
  entry: MemoryRead;
  unknown?: readonly string[];
  more?: readonly (readonly [string, ReactNode])[];
}) {
  const metadata = note.metadata;
  const fields = new Map<string, ReactNode>([
    ['created_at', time(metadata.created_at)],
    ['updated_at', time(metadata.updated_at)],
    ['confidence', metadata.confidence],
  ]);
  if (metadata.last_confirmed_at) fields.set('last_confirmed_at', time(metadata.last_confirmed_at));
  for (const field of unknown) fields.set(field, '未知');
  const creator = provenance?.creator;
  const rows: (readonly [string, ReactNode])[] = [
    ['文件', <code key="path">{path}</code>],
    ['创建者', creator?.session_name_at_write ?? creator?.session_id ?? '来源未记'],
    ...Array.from(fields, ([field, value]) => [noteFieldLabel(field), value] as const),
    ...more,
  ];
  return (
    <dl className="memory-note-fields">
      {rows.map(([name, value]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Whether a note goes with every conversation. */
export function StandingToggle({
  entry: { path, note },
  standing,
  busy,
  onStanding,
}: {
  entry: MemoryRead;
  standing: boolean;
  busy: boolean;
  onStanding: (enabled: boolean) => void;
}) {
  const { status } = note.metadata;
  return (
    <div className="setting-row">
      <HintName name="常驻" hint="每个会话都带上这条笔记" />
      {standing && status === 'superseded' ? <span className="setting-value">已被取代</span> : null}
      <ToggleSwitch
        checked={standing}
        disabled={busy || (!standing && status !== 'active' && status !== 'conflicted')}
        label={`常驻 ${path}`}
        onCheckedChange={onStanding}
      />
    </div>
  );
}

export function MemoryNoteDetails({
  entry,
  unknown,
  standing,
  standingBusy,
  onStanding,
}: {
  entry: MemoryRead;
  unknown: readonly string[];
  standing: boolean;
  standingBusy: boolean;
  onStanding: (enabled: boolean) => void;
}) {
  return (
    <details className="memory-note-more">
      <summary>{entry.path}</summary>
      <NoteFields entry={entry} unknown={unknown} />
      <StandingToggle
        entry={entry}
        standing={standing}
        busy={standingBusy}
        onStanding={onStanding}
      />
      <pre className="peer-inbox-result">{entry.note.body}</pre>
    </details>
  );
}
