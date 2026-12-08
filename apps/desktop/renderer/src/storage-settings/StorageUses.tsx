import { useId, useState } from 'react';
import type { StorageUse, StorageUseKind } from '@aura/contracts/generated';
import { Tile } from '../ui/SettingsPage';
import { arcs } from './arcs';
import { size } from './size';
import './storage-uses.css';

const NAMES: Record<StorageUseKind, string> = {
  sessions: '会话与索引',
  execution: '执行记录',
  backups: '备份',
  memory: '记忆',
  window: '界面与浏览器',
  worktrees: '工作副本',
  extensions: '扩展与工具',
  other: '日志与其他',
};

const RADIUS = 80;
const ROUND = 2 * Math.PI * RADIUS;
const share = (bytes: number, total: number): string => {
  const percent = (bytes / total) * 100;
  return percent < 1 ? '< 1%' : `${Math.round(percent)}%`;
};

/** What the data takes by what it is for: a ring that draws itself once, and every kind's size. */
export function StorageUses({ uses }: { uses: readonly StorageUse[] }) {
  const [pointed, setPointed] = useState<StorageUseKind>();
  const mask = useId();
  const shown = uses.filter(({ bytes }) => bytes > 0);
  const total = shown.reduce((sum, { bytes }) => sum + bytes, 0);
  const slices = arcs(
    shown.map(({ bytes }) => bytes),
    ROUND,
  );
  const told = shown.find(({ kind }) => kind === pointed);
  const point = (kind: StorageUseKind) => ({
    'data-kind': kind,
    'data-pointed': pointed === undefined ? undefined : pointed === kind,
    onPointerEnter: () => setPointed(kind),
    onPointerLeave: () => setPointed(undefined),
  });
  return (
    <Tile name="占用" className="storage-uses">
      <div className="storage-uses-body">
        <div className="storage-ring">
          <svg aria-hidden="true" viewBox="0 0 200 200">
            <mask id={mask}>
              <circle className="storage-ring-sweep" cx="100" cy="100" pathLength="1" r={RADIUS} />
            </mask>
            <circle className="storage-ring-bed" cx="100" cy="100" r={RADIUS} />
            <g mask={`url(#${mask})`}>
              {shown.map(({ kind }, at) => (
                <circle
                  className="storage-slice"
                  cx="100"
                  cy="100"
                  key={kind}
                  r={RADIUS}
                  strokeDasharray={`${slices[at]!.length} ${ROUND}`}
                  strokeDashoffset={-slices[at]!.from}
                  {...point(kind)}
                />
              ))}
            </g>
          </svg>
          <p className="storage-ring-words">
            <strong>{size(told?.bytes ?? total)}</strong>
            <span>{told ? NAMES[told.kind] : '数据'}</span>
          </p>
        </div>
        <ul aria-label="占用明细" className="storage-legend">
          {shown.map(({ kind, bytes }) => (
            <li key={kind} {...point(kind)}>
              <i aria-hidden="true" />
              <span>{NAMES[kind]}</span>
              <b>{size(bytes)}</b>
              <em>{share(bytes, total)}</em>
            </li>
          ))}
        </ul>
      </div>
    </Tile>
  );
}
