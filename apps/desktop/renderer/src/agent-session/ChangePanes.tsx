import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { CollapsiblePaneResizer } from '../CollapsiblePaneResizer';

/** Keep both panes readable, including when the window is zoomed during a drag. */
export function ChangePanes({
  files,
  preview,
  compact,
}: {
  files: ReactNode;
  preview: ReactNode;
  compact: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const id = useId();
  const [total, setTotal] = useState(820);
  const [ratio, setRatio] = useState(0.31);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    function size() {
      if (el && el.clientWidth > 0) setTotal(el.clientWidth);
    }
    size();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(size);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const space = Math.max(1, total - 10);
  const minimum = Math.min(176, Math.round(space * 0.36));
  const maximum = Math.max(
    minimum,
    Math.min(Math.floor(space * 0.56), space - Math.min(260, Math.ceil(space * 0.5))),
  );
  const width = Math.max(minimum, Math.min(Math.round(space * ratio), maximum));
  return (
    <div
      className="turn-change-panes"
      data-compact={compact}
      ref={ref}
      style={{ gridTemplateColumns: `${width}px 10px minmax(0, 1fr)` }}
    >
      <div className="turn-change-files" id={id}>
        {files}
      </div>
      <CollapsiblePaneResizer
        className="turn-change-divider"
        label="调整文件列表宽度"
        controls={id}
        direction="left"
        width={width}
        minimum={minimum}
        maximum={maximum}
        onResize={(pixels) => setRatio(pixels / space)}
      />
      {preview}
    </div>
  );
}
