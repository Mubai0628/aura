import { useId, type ReactNode } from 'react';
import { AppIcon, type IconName } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { CanvasLegend } from './CanvasLegend';
import type { ToolPanel } from './page-state';

interface Props {
  readonly search: string;
  readonly onSearch: (value: string) => void;
  readonly onSearchNext: () => void;
  readonly matchCount: number | undefined;
  readonly filterCount: number;
  readonly filters: (id: string) => ReactNode;
  /** The panel folded out under the strip. */
  readonly panel: ToolPanel | undefined;
  readonly onPanel: (panel: ToolPanel | undefined) => void;
  readonly layout: 'canvas' | 'list';
  readonly onLayout: (layout: 'canvas' | 'list') => void;
  readonly canReset: boolean;
  readonly onReset: () => void;
  readonly canUndo: boolean;
  readonly onUndo: () => void;
  readonly busy: boolean;
}

/** The strip over the canvas's top right corner: search, then one small button for each tool. */
export function CanvasTools(props: Props) {
  const open = props.panel;
  const panelId = useId();
  const expanded = open !== undefined || props.search.length > 0;
  const panel = (which: ToolPanel) => ({
    'aria-expanded': open === which,
    'aria-controls': open === which ? panelId : undefined,
    onClick: () => props.onPanel(open === which ? undefined : which),
  });
  return (
    <div className="memory-tools memory-card" data-expanded={expanded ? '' : undefined}>
      <div className="memory-tools-row" role="toolbar" aria-label="记忆画布工具">
        <label className="memory-search">
          <AppIcon name="search" size={15} />
          <input
            type="search"
            aria-label="搜索记忆"
            value={props.search}
            placeholder="搜索记忆"
            onChange={(event) => props.onSearch(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter') {
                event.preventDefault();
                props.onSearchNext();
              }
            }}
          />
          <span className="memory-matches" role="status" title="按 Enter 逐条定位">
            {props.matchCount === undefined
              ? ''
              : props.matchCount
                ? `${props.matchCount} 条`
                : '没有匹配'}
          </span>
        </label>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label={props.filterCount ? `筛选（${props.filterCount}）` : '筛选'}
          title="筛选"
          data-on={props.filterCount ? '' : undefined}
          {...panel('filters')}
        >
          <AppIcon name="filter" />
        </button>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label="列表"
          title="列表"
          aria-pressed={props.layout === 'list'}
          onClick={() => props.onLayout(props.layout === 'list' ? 'canvas' : 'list')}
        >
          <AppIcon name="list" />
        </button>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label="重置位置"
          title={props.canReset ? '重置位置' : '当前已是自动布局位置'}
          disabled={!props.canReset || props.busy}
          onClick={props.onReset}
        >
          <AppIcon name="refresh" />
        </button>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label="撤销"
          title="撤销"
          disabled={!props.canUndo || props.busy}
          onClick={props.onUndo}
        >
          <ToolIcon name="undo-2" size={16} />
        </button>
        <button
          type="button"
          className="icon-button memory-tool"
          aria-label="图例"
          title="图例"
          {...panel('legend')}
        >
          <AppIcon name="help" />
        </button>
      </div>
      {open === 'filters' ? props.filters(panelId) : null}
      {open === 'legend' ? <CanvasLegend id={panelId} /> : null}
    </div>
  );
}

const ZOOMS: readonly [string, IconName, number | undefined][] = [
  ['缩小', 'minus', 0.8],
  ['放大', 'plus', 1.25],
  ['显示全部', 'expand', undefined],
];

/** Zooming, beside the gear. */
export function CanvasZoom({
  onZoom,
  onFit,
}: {
  onZoom: (factor: number) => void;
  onFit: () => void;
}) {
  return (
    <div className="memory-zoom memory-card" role="group" aria-label="缩放">
      {ZOOMS.map(([label, icon, factor]) => (
        <button
          key={label}
          type="button"
          className="icon-button memory-tool"
          aria-label={label}
          title={label}
          onClick={() => (factor === undefined ? onFit() : onZoom(factor))}
        >
          <AppIcon name={icon} />
        </button>
      ))}
    </div>
  );
}
