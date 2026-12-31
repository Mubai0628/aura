import { memo, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import type { AgentChangeEntry } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ChangePanes } from './ChangePanes';
import { canRestoreFile } from './turn-continuation';

const KIND: Record<AgentChangeEntry['kind'], string> = {
  created: '新建',
  changed: '修改',
  deleted: '删除',
  conflict: '冲突',
  restored: '已回退',
  interrupted: '待核对',
};

// A single bounded patch can still have tens of thousands of very short lines.
// Group adjacent lines so changing a checkbox never rebuilds all those nodes.
const FileDiff = memo(function FileDiff({
  diff,
  path,
  reapply,
}: {
  diff: string;
  path: string;
  reapply: boolean;
}) {
  const content = diff.replace(
    /^--- original\n\+\+\+ modified\n/u,
    reapply ? '--- 当前文件\n+++ 重新应用后\n' : '--- 当前文件\n+++ 回退后\n',
  );
  const runs: { side: 'added' | 'removed' | undefined; lines: string[] }[] = [];
  for (const line of content.split('\n')) {
    const side = line.startsWith('+') ? 'added' : line.startsWith('-') ? 'removed' : undefined;
    const last = runs.at(-1);
    if (last && last.side === side) last.lines.push(line);
    else runs.push({ side, lines: [line] });
    if (runs.length > 512) break;
  }
  return (
    <pre className="code-block" tabIndex={0} aria-label={'差异 ' + path}>
      {runs.length > 512
        ? content
        : runs.map(({ side, lines }, index) => (
            <span key={index} data-side={side}>
              {lines.join('\n') + (index + 1 < runs.length ? '\n' : '')}
            </span>
          ))}
    </pre>
  );
});

interface FilesProps {
  entries: AgentChangeEntry[];
  initialPath?: string | undefined;
  selection: ReadonlySet<string>;
  disabled: boolean;
  allowReapply: boolean;
  lockReason?: string | undefined;
  onSelect: (next: Set<string>) => void;
}

function moveFocus(event: KeyboardEvent<HTMLUListElement>) {
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
  const rows = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>('input:enabled,button'),
  );
  const current = rows.indexOf(event.target as HTMLElement);
  const index =
    event.key === 'Home'
      ? 0
      : event.key === 'End'
        ? rows.length - 1
        : current + (event.key === 'ArrowDown' ? 1 : -1);
  event.preventDefault();
  rows[index]?.focus();
}

export function TurnChangeFiles({
  entries,
  initialPath,
  selection,
  disabled,
  allowReapply,
  lockReason,
  onSelect,
}: FilesProps) {
  const previewId = useId();
  const [viewed, setViewed] = useState(initialPath);
  const list = useRef<HTMLUListElement>(null);
  useLayoutEffect(() => {
    if (initialPath) {
      list.current?.querySelector('[data-current="true"]')?.scrollIntoView?.({ block: 'nearest' });
    }
  }, [initialPath]);
  const anchor = useRef<string>(undefined);
  const active = entries.find((entry) => entry.path === viewed) ?? entries[0];
  if (!active) return null;
  const selectable = (entry: AgentChangeEntry) =>
    canRestoreFile(entry) || (allowReapply && !!entry.can_reapply);
  const available = entries.filter(selectable);
  const noneSelectable = available.length === 0;
  const partialSelectable = available.length > 0 && available.length < entries.length;
  const all = available.length > 0 && selection.size === available.length;
  const banner = noneSelectable
    ? lockReason || entries[0]?.reason
    : disabled
      ? lockReason
      : undefined;
  const reapply = !!active.can_reapply;
  const title = reapply ? '重新应用预览' : '回退预览';

  function toggle(index: number, shift: boolean) {
    const path = entries[index]!.path;
    setViewed(path);
    const start = shift ? entries.findIndex((e) => e.path === anchor.current) : -1;
    const range =
      start < 0
        ? [entries[index]!]
        : entries.slice(Math.min(start, index), Math.max(start, index) + 1);
    if (start < 0) anchor.current = path;
    const next = new Set(selection);
    for (const entry of range) {
      if (!selectable(entry)) continue;
      if (selection.has(path)) next.delete(entry.path);
      else next.add(entry.path);
    }
    onSelect(next);
  }

  return (
    <ChangePanes
      compact={entries.length <= 4 && entries.every((e) => e.diff.split('\n', 9).length < 9)}
      files={
        <>
          {noneSelectable ? (
            <div className="turn-change-heading change-list-readonly">
              文件改动 <span>{entries.length} 个文件 · 仅查看</span>
            </div>
          ) : (
            <label className="turn-change-heading change-select-all">
              <input
                type="checkbox"
                aria-label="全选文件"
                checked={all}
                disabled={disabled || available.length === 0}
                ref={(el) => {
                  if (el) el.indeterminate = selection.size > 0 && !all;
                }}
                onChange={() => {
                  anchor.current = undefined;
                  onSelect(new Set(all ? [] : available.map((entry) => entry.path)));
                }}
              />
              {partialSelectable ? '全选可回退项' : '全选'}{' '}
              <span>
                {partialSelectable
                  ? `${available.length} / ${entries.length} 个文件`
                  : `${entries.length} 个文件`}
              </span>
            </label>
          )}
          {banner ? (
            <p className="turn-change-lock-note" role="note">
              <AppIcon name="warning" size={14} />
              <span>{banner}</span>
            </p>
          ) : null}
          <ul
            className="turn-change-list"
            ref={list}
            aria-label="本次文件改动"
            onKeyDown={moveFocus}
          >
            {entries.map((entry, index) => {
              const { path, kind } = entry;
              const checked = selection.has(path);
              const focus = () => setViewed(path);
              const rowDisabledReason = entry.reason || '该文件当前不可回退';
              const name = (
                <>
                  <bdi>{path}</bdi>
                  <span data-kind={kind}>{KIND[kind]}</span>
                </>
              );
              return (
                <li
                  key={path}
                  className="turn-change"
                  data-current={active === entry}
                  data-checked={checked}
                  onMouseEnter={focus}
                  onFocus={focus}
                >
                  {noneSelectable ? (
                    <button
                      type="button"
                      className="turn-change-row is-inspect is-readonly"
                      aria-label={'查看差异 ' + path}
                      aria-controls={previewId}
                      title={entry.reason || path}
                      onClick={focus}
                    >
                      {name}
                    </button>
                  ) : selectable(entry) && !disabled ? (
                    <label
                      className="turn-change-row"
                      title={path}
                      onClick={(e) => {
                        if (e.shiftKey && !(e.target instanceof HTMLInputElement)) {
                          e.preventDefault();
                          toggle(index, true);
                        }
                      }}
                    >
                      <input
                        type="checkbox"
                        aria-label={path}
                        aria-controls={previewId}
                        checked={checked}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter' && !e.repeat) {
                            e.preventDefault();
                            toggle(index, e.shiftKey);
                          }
                        }}
                        onChange={(e) =>
                          toggle(
                            index,
                            e.nativeEvent instanceof MouseEvent && e.nativeEvent.shiftKey,
                          )
                        }
                      />
                      {name}
                    </label>
                  ) : (
                    <div className="turn-change-row is-inspect" title={rowDisabledReason}>
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled
                        aria-label={path}
                        title={rowDisabledReason}
                      />
                      <button
                        type="button"
                        aria-label={'查看差异 ' + path}
                        aria-controls={previewId}
                        title={rowDisabledReason}
                        onClick={focus}
                      >
                        {name}
                      </button>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </>
      }
      preview={
        <section id={previewId} className="turn-change-preview" aria-label={title}>
          <div className="turn-change-heading">
            {title}
            {entries.length > 1 ? (
              <bdi className="turn-change-filename" title={active.path}>
                {'· ' + active.path}
              </bdi>
            ) : null}
            {active.kind === 'created' && canRestoreFile(active) ? (
              <span className="will-delete">将移除新建文件</span>
            ) : null}
          </div>
          <FilePreview key={active.path} entry={active} />
        </section>
      }
    />
  );
}

function FilePreview({ entry }: { entry: AgentChangeEntry }) {
  const { kind, diff, path } = entry;
  return (
    <div className="turn-change-detail">
      {entry.had_changes && kind !== 'restored' ? <p>任务开始前，这个文件就有改动。</p> : null}
      {entry.keeps_edits && canRestoreFile(entry) ? <p>回退时会保留之后的独立改动。</p> : null}
      {kind === 'interrupted' && canRestoreFile(entry) ? (
        <p>上次回退中断，请核对当前差异后再选择。</p>
      ) : null}
      {entry.reason ? <p>{entry.reason}</p> : null}
      {kind === 'restored' && !entry.can_reapply && !entry.reason ? (
        <p role="status">此文件已回退。</p>
      ) : diff ? (
        <FileDiff path={path} diff={diff} reapply={!!entry.can_reapply} />
      ) : !entry.reason ? (
        <p>没有可显示的文本差异。</p>
      ) : null}
    </div>
  );
}
