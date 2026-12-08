import { BLOCK } from './camera';
import { pixelDisc } from '../pixel-icons/pixel-art';

type Kind = 'global' | 'project' | 'workspace' | 'history' | 'standing' | 'fixed';

const OUTSIDE = pixelDisc(8);
const INSIDE = pixelDisc(8, 1);
const BODY = pixelDisc(8, 2);
const MIDDLE = pixelDisc(8, 3);

/** One of the canvas's balls at its pixel size: a rim, then a face unless hollow. */
function LegendDisc({ kind }: { kind: Kind }) {
  return (
    <svg
      className={`memory-legend-disc is-${kind}`}
      aria-hidden="true"
      width={8 * BLOCK}
      height={8 * BLOCK}
      viewBox="0 0 8 8"
      shapeRendering="crispEdges"
    >
      <path className="memory-legend-rim" fillRule="evenodd" d={OUTSIDE + INSIDE} />
      {kind === 'history' ? null : <path className="memory-legend-face" d={INSIDE} />}
      {kind === 'workspace' ? <path className="memory-legend-middle" d={BODY} /> : null}
      {kind === 'fixed' ? (
        <>
          <path className="memory-legend-gap" d="M4 0h4v4h-4z" />
          <path className="memory-legend-middle" d="M5 0h3v3h-3z" />
        </>
      ) : null}
      {kind === 'standing' ? <path className="memory-legend-middle" d={MIDDLE} /> : null}
    </svg>
  );
}

const BALLS: readonly [Kind, string][] = [
  ['global', '全局记忆；关联越多，球越大'],
  ['project', '项目记忆'],
  ['workspace', '项目，双击进入'],
  ['history', '历史'],
  ['standing', '常驻'],
  ['fixed', '固定了位置，不被带动'],
];

export function CanvasLegend({ id }: { id: string }) {
  return (
    <section className="memory-legend" id={id} aria-label="图例">
      <ul>
        {BALLS.map(([kind, meaning]) => (
          <li key={kind}>
            <LegendDisc kind={kind} />
            {meaning}
          </li>
        ))}
        <li>
          <b className="is-automatic" />
          Aura 算出的关联，越深越强
        </li>
        <li>
          <b className="is-explicit" />
          手动连的线与笔记里写明的关系
        </li>
      </ul>
    </section>
  );
}
