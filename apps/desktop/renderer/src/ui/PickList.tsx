import { useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { Segmented } from './Segmented';
import { Stone } from './Stone';
import { Ask, Wipe } from './Wipe';
import './pick-list.css';

export interface PickRow {
  readonly id: string;
  /** What the filter looks through. */
  readonly words: string;
  /** Which of the list's `filters` it belongs to. */
  readonly group?: string | undefined;
  /** What a screen reader calls it. */
  readonly label: string;
  readonly content: ReactNode;
}

/** Something done to every row that is ticked. */
export interface PickAction {
  readonly name: string;
  readonly icon: ReactNode;
  readonly tone?: 'danger' | undefined;
  /** Asked on the same line first. */
  readonly ask?: ((count: number, ids: readonly string[]) => string) | undefined;
  /** What agreeing means, when the question alone does not say it all. */
  readonly about?: string | undefined;
  /** Answers which rows it was done to, and takes them off the list once they have faded out. */
  readonly run: (
    ids: readonly string[],
  ) => Promise<{ readonly done: readonly string[]; readonly settle: () => void }>;
}

/** A list to look through: filter it, tick what is on the page, act on all of it at once. */
export function PickList({
  label,
  noun,
  rows,
  filters,
  actions,
  size = 9,
  loading = false,
}: {
  label: string;
  /** What a row is: 没有线、没有记忆. */
  noun: string;
  rows: readonly PickRow[];
  filters?: readonly (readonly [string, string])[] | undefined;
  actions: readonly PickAction[];
  /** How many rows a page has. */
  size?: number | undefined;
  /** More rows may still come. */
  loading?: boolean | undefined;
}) {
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [leaving, setLeaving] = useState<ReadonlySet<string>>(new Set());
  const [words, setWords] = useState('');
  const [group, setGroup] = useState('');
  const [page, setPage] = useState(0);
  const [asking, setAsking] = useState<PickAction>();
  const [running, setRunning] = useState<string>();
  const runningRef = useRef(false);
  const list = useRef<HTMLUListElement>(null);
  const found = useMemo(() => {
    const wanted = words.trim().toLocaleLowerCase();
    return rows.filter(
      (row) =>
        (!group || row.group === group) &&
        (!wanted || row.words.toLocaleLowerCase().includes(wanted)),
    );
  }, [rows, group, words]);
  // A row that has gone, or that the filter hides, is not acted on.
  const chosen = useMemo(() => found.filter((row) => picked.has(row.id)), [found, picked]);
  const pages = Math.max(1, Math.ceil(found.length / size));
  const at = Math.min(page, pages - 1);
  const here = found.slice(at * size, at * size + size);
  const ticked = here.filter((row) => picked.has(row.id)).length;
  const pick = (targets: readonly PickRow[], on: boolean) =>
    setPicked((now) => {
      const next = new Set(now);
      for (const row of targets) {
        if (on) next.add(row.id);
        else next.delete(row.id);
      }
      return next;
    });
  const run = async (action: PickAction) => {
    if (runningRef.current || running) return;
    runningRef.current = true;
    setRunning(action.name);
    try {
      const { done, settle } = await action.run(chosen.map((row) => row.id));
      const gone = new Set(done);
      setLeaving(gone);
      await faded(list.current);
      settle();
      setPicked((now) => new Set([...now].filter((id) => !gone.has(id))));
    } finally {
      runningRef.current = false;
      setAsking(undefined);
      setLeaving(new Set());
      setRunning(undefined);
    }
  };
  return (
    <section aria-label={label} className="pick">
      <div className="pick-bar">
        <label className="pick-search">
          <AppIcon name="search" size={12} />
          <input
            aria-label={`筛选${noun}`}
            placeholder="筛选"
            value={words}
            onChange={(event) => {
              setWords(event.target.value);
              setPage(0);
            }}
          />
        </label>
        {filters ? (
          <Segmented
            label="范围"
            options={[['', '全部'], ...filters]}
            value={group}
            onChange={(value) => {
              setGroup(value);
              setPage(0);
            }}
          />
        ) : null}
      </div>
      <Wipe
        over={asking !== undefined}
        other={
          asking ? (
            <Ask
              about={asking.about}
              busy={running !== undefined}
              question={
                asking.ask?.(
                  chosen.length,
                  chosen.map((row) => row.id),
                ) ?? ''
              }
              yes={`确认${asking.name}`}
              onNo={() => setAsking(undefined)}
              onYes={() => void run(asking)}
            />
          ) : null
        }
      >
        <div className="pick-bar is-second">
          <label className="pick-all">
            <input
              checked={here.length > 0 && ticked === here.length}
              disabled={!here.length}
              ref={(box) => {
                if (box) box.indeterminate = ticked > 0 && ticked < here.length;
              }}
              type="checkbox"
              onChange={(event) => pick(here, event.target.checked)}
            />
            本页
          </label>
          <span aria-live="polite" className="pick-count">
            {chosen.length ? `已选 ${chosen.length}` : `${found.length} 条`}
          </span>
          {actions.map((action) => (
            <Stone
              busy={running === action.name && !asking}
              disabled={!chosen.length || running !== undefined}
              key={action.name}
              label={`${action.name}选中的${noun}`}
              tip={action.name}
              tone={action.tone}
              onClick={() => (action.ask ? setAsking(action) : void run(action))}
            >
              {action.icon}
            </Stone>
          ))}
        </div>
      </Wipe>
      <ul
        className="pick-rows"
        key={`${at}-${group}`}
        ref={list}
        style={
          { '--pick-rows': Math.min(size, rows.length) } as CSSProperties & Record<string, number>
        }
      >
        {here.map((row) => (
          <li data-leaving={leaving.has(row.id) ? '' : undefined} key={row.id}>
            <label>
              <input
                aria-label={row.label}
                checked={picked.has(row.id)}
                disabled={running !== undefined}
                type="checkbox"
                onChange={(event) => pick([row], event.target.checked)}
              />
              <span className="pick-words">{row.content}</span>
            </label>
          </li>
        ))}
        {here.length ? null : (
          <li className="pick-none">{loading ? '正在读取…' : `没有${noun}`}</li>
        )}
      </ul>
      {rows.length > size ? (
        <nav aria-label={`${label}分页`} className="pick-pages" hidden={pages === 1}>
          <button
            aria-label="上一页"
            className="icon-button"
            disabled={at === 0}
            type="button"
            onClick={() => setPage(at - 1)}
          >
            <AppIcon name="chevron-left" size={12} />
          </button>
          {at + 1} / {pages}
          <button
            aria-label="下一页"
            className="icon-button"
            disabled={at + 1 === pages}
            type="button"
            onClick={() => setPage(at + 1)}
          >
            <AppIcon name="chevron-right" size={12} />
          </button>
        </nav>
      ) : null}
    </section>
  );
}

/** Waits until the rows that leave have faded out. */
async function faded(list: HTMLElement | null): Promise<void> {
  if (typeof list?.getAnimations !== 'function') return;
  await new Promise((frame) => requestAnimationFrame(frame));
  await Promise.allSettled(
    list.getAnimations({ subtree: true }).map((animation) => animation.finished),
  );
}
