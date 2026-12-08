import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { still } from '../motion/still';
import type { DrawerPage } from './page-state';

const PAGES: readonly (readonly [DrawerPage, string])[] = [
  ['general', '通用'],
  ['vectors', '向量'],
  ['hidden', '隐藏线'],
  ['forgotten', '遗忘记忆'],
  ['keys', '快捷键'],
];

const SHORTCUTS: readonly (readonly [readonly string[], string])[] = [
  [['拖动空白处'], '平移'],
  [['滚轮'], '缩放'],
  [['+', '-', '0'], '放大 缩小 全部'],
  [['拖动记忆'], '移动，带动相连的'],
  [['方向键'], '走到相连的记忆'],
  [['Enter', '双击'], '打开'],
  [['Alt', '拖动'], '连线'],
  [['L'], '连线，Esc 取消'],
  [['H'], '隐藏选中的线'],
  [['Delete'], '删除选中的手动线'],
  [['Ctrl', 'Z'], '撤销'],
  [['右键'], '菜单'],
];

interface Props {
  readonly open: boolean;
  readonly page: DrawerPage;
  readonly onPage: (page: DrawerPage) => void;
  /** Whose memories the pages are about; another's come in as a page of their own. */
  readonly place: string;
  /** The page in view, but for the shortcuts. */
  readonly children: ReactNode;
}

/** The settings, behind the round pixel gear; the drawer opens out of it while the gear turns. */
export function SettingsDrawer({ open, page, onPage, place, children }: Props) {
  // A closing drawer stays until it has gone back into the gear.
  const [shown, setShown] = useState(open);
  if (shown !== open && (open || still())) setShown(open);
  // A drawer the page was left with is there again without opening.
  const [left, setLeft] = useState(open);
  if (left && !open) setLeft(false);
  if (!shown) return null;
  return (
    <aside
      className="memory-drawer"
      aria-label="记忆设置"
      data-open={open ? '' : undefined}
      data-left={left ? '' : undefined}
      inert={!open}
      onTransitionEnd={(event) => {
        if (!open && event.target === event.currentTarget && event.propertyName === 'visibility')
          setShown(false);
      }}
    >
      <Tabs page={page} onPage={onPage} />
      <Page key={`${page}-${place}`} at={PAGES.findIndex(([id]) => id === page)}>
        {page === 'keys' ? <Shortcuts /> : children}
      </Page>
    </aside>
  );
}

function Tabs({ page, onPage }: Pick<Props, 'page' | 'onPage'>) {
  const tabs = useRef<HTMLDivElement>(null);
  const [mark, setMark] = useState<{ left: number; width: number }>();
  useLayoutEffect(() => {
    let disposed = false;
    const measure = () => {
      const tab = tabs.current?.querySelector<HTMLElement>('[aria-selected="true"]');
      if (tab && !disposed) setMark({ left: tab.offsetLeft, width: tab.offsetWidth });
    };
    measure();
    void document.fonts?.ready.then(measure);
    return () => {
      disposed = true;
    };
  }, [page]);
  return (
    <div
      className="memory-drawer-tabs"
      role="tablist"
      aria-label="设置分页"
      ref={tabs}
      onKeyDown={(event) => {
        const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
        if (by === undefined) return;
        event.preventDefault();
        const at = PAGES.findIndex(([id]) => id === page);
        const next = (at + by + PAGES.length) % PAGES.length;
        onPage(PAGES[next]![0]);
        (event.currentTarget.children[next] as HTMLElement).focus();
      }}
    >
      {PAGES.map(([id, label]) => (
        <button
          key={id}
          type="button"
          role="tab"
          aria-selected={page === id}
          className="memory-drawer-tab"
          tabIndex={page === id ? 0 : -1}
          onClick={() => onPage(id)}
        >
          {label}
        </button>
      ))}
      {mark ? (
        <span
          aria-hidden="true"
          className="memory-drawer-mark"
          style={{ transform: `translateX(${mark.left}px) scaleX(${mark.width / 100})` }}
        />
      ) : null}
    </div>
  );
}

/** Where the last page stood, so the next one comes in from its side. */
let before = 0;

function Page({ at, children }: { at: number; children: ReactNode }) {
  const [way] = useState(() => Math.sign(at - before) * 14);
  useLayoutEffect(() => {
    before = at;
  }, [at]);
  return (
    <div
      className="memory-drawer-page"
      role="tabpanel"
      aria-label={PAGES[at]![1]}
      style={{ '--way': `${way}px` } as CSSProperties}
    >
      {children}
    </div>
  );
}

const Shortcuts = () => (
  <dl className="memory-keys" id="memory-canvas-keys">
    {SHORTCUTS.map(([keys, action]) => (
      <div key={action}>
        <dt>
          {keys.map((key) => (
            <kbd key={key}>{key}</kbd>
          ))}
        </dt>
        <dd>{action}</dd>
      </div>
    ))}
  </dl>
);
