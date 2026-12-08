import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { nodeSummary } from './canvas-words';
import { keepPageState, pageState } from './page-state';
import { byTitle, type Scene } from './scene';

const PAGE = 200;

/**
 * The screen-reader alternative to the canvas: the same nodes, filters and selection,
 * as a list of buttons sorted by title.
 */
export function MemoryList({
  place,
  scene,
  selected,
  matches,
  onSelect,
  onActivate,
}: {
  /** The view this lists, under which its scroll position is kept. */
  place: string;
  scene: Scene;
  selected: number | undefined;
  matches: ReadonlySet<number> | undefined;
  onSelect: (node: number) => void;
  onActivate: (node: number) => void;
}) {
  const [left] = useState(() => pageState().list[place] ?? { limit: PAGE, top: 0 });
  const [limit, setLimit] = useState(left.limit);
  const box = useRef<HTMLDivElement>(null);
  const sorted = useMemo(() => byTitle(scene, scene.nodes.keys()), [scene]);
  const rows = matches ? sorted.filter((i) => matches.has(i)) : sorted;
  const filled = rows.length > 0;
  useLayoutEffect(() => {
    if (filled && box.current) box.current.scrollTop = left.top;
  }, [filled, left]);
  const keep = (limit: number, top: number) =>
    keepPageState({ list: { ...pageState().list, [place]: { limit, top } } });
  if (!rows.length) return <p className="memory-hint memory-list-empty">没有要显示的记忆。</p>;
  return (
    <div
      className="memory-list"
      ref={box}
      onScroll={(event) => keep(limit, event.currentTarget.scrollTop)}
    >
      <ul aria-label="记忆列表">
        {rows.slice(0, limit).map((i) => {
          const node = scene.nodes[i]!.node;
          return (
            <li key={scene.nodes[i]!.key}>
              <button
                type="button"
                className="memory-list-row"
                aria-current={i === selected ? 'true' : undefined}
                onClick={() => onSelect(i)}
                onDoubleClick={() => onActivate(i)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' && i === selected) {
                    event.preventDefault();
                    onActivate(i);
                  }
                }}
              >
                <span className="memory-list-title">{node.title}</span>
                <span className="memory-hint">{nodeSummary(node)}</span>
              </button>
            </li>
          );
        })}
      </ul>
      {rows.length > limit ? (
        <button
          type="button"
          className="button"
          onClick={() => {
            setLimit(limit + PAGE);
            keep(limit + PAGE, box.current?.scrollTop ?? 0);
          }}
        >
          再显示 {Math.min(PAGE, rows.length - limit)} 条（共 {rows.length} 条）
        </button>
      ) : null}
    </div>
  );
}
