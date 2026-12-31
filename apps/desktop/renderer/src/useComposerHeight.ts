import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ChangeEvent,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
  type RefObject,
} from 'react';

const DEFAULT_HEIGHT = 68;
const MIN = 54;
const MAX = 260;
const clamp = (value: number) => Math.min(MAX, Math.max(MIN, Math.round(value)));

function measureTextareaHeight(area: HTMLTextAreaElement): number {
  if (!area.value) return DEFAULT_HEIGHT;
  const clientHeight = area.clientHeight;
  const scrollHeight = area.scrollHeight;
  // Detached/test environments report clientHeight === 0; honor scrollHeight without style writes.
  if (clientHeight <= 0) {
    return scrollHeight > 0
      ? Math.min(MAX, Math.max(DEFAULT_HEIGHT, Math.ceil(scrollHeight)))
      : DEFAULT_HEIGHT;
  }
  // Growing (or already at/below default height): scrollHeight already reports the full content
  // height, so probing at 0px is unnecessary.
  if (scrollHeight > clientHeight || clientHeight <= DEFAULT_HEIGHT) {
    return Math.min(MAX, Math.max(DEFAULT_HEIGHT, Math.ceil(scrollHeight)));
  }
  const prevHeight = area.style.height;
  area.style.height = '0px';
  const measured = area.scrollHeight;
  area.style.height = prevHeight;
  return measured > 0
    ? Math.min(MAX, Math.max(DEFAULT_HEIGHT, Math.ceil(measured)))
    : DEFAULT_HEIGHT;
}

export interface UseComposerHeightOptions {
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  draft?: string;
  sessionId?: string;
}

/** Auto-sizes the composer with its content up to MAX until the user drags the resize handle. */
export function useComposerHeight(options: UseComposerHeightOptions = {}) {
  const { textareaRef, draft, sessionId } = options;
  const [height, setHeight] = useState(DEFAULT_HEIGHT);
  const heightRef = useRef(DEFAULT_HEIGHT);
  const manual = useRef(false);
  const lastMeasured = useRef<
    { sessionId: string | undefined; value: string; width: number } | undefined
  >(undefined);
  const lastWidth = useRef(0);
  const resizeRaf = useRef<number | undefined>(undefined);
  const drag = useRef<{ pointerId: number; startHeight: number; startY: number } | undefined>(
    undefined,
  );

  const clearResizing = useCallback(
    (area?: HTMLTextAreaElement | null) => {
      if (resizeRaf.current !== undefined) {
        window.cancelAnimationFrame(resizeRaf.current);
        resizeRaf.current = undefined;
      }
      const target = area ?? textareaRef?.current;
      const composer = target?.closest<HTMLElement>('.composer');
      if (composer) delete composer.dataset.resizing;
    },
    [textareaRef],
  );

  const markResizing = useCallback((area: HTMLTextAreaElement) => {
    const composer = area.closest<HTMLElement>('.composer');
    if (!composer) return;
    composer.dataset.resizing = 'true';
    if (resizeRaf.current !== undefined) window.cancelAnimationFrame(resizeRaf.current);
    resizeRaf.current = window.requestAnimationFrame(() => {
      resizeRaf.current = undefined;
      delete composer.dataset.resizing;
    });
  }, []);

  const measureAndSync = useCallback(
    (element?: HTMLTextAreaElement | null, force = false) => {
      if (manual.current) return;
      const area = element ?? textareaRef?.current;
      if (!area) return;
      const value = area.value;
      const width = Math.round(area.clientWidth);
      const prev = lastMeasured.current;
      if (
        !force &&
        prev &&
        prev.sessionId === sessionId &&
        prev.value === value &&
        prev.width === width
      ) {
        return;
      }
      lastMeasured.current = { sessionId, value, width };
      const next = measureTextareaHeight(area);
      if (next === heightRef.current) return;
      heightRef.current = next;
      markResizing(area);
      setHeight(next);
    },
    [textareaRef, sessionId, markResizing],
  );

  useLayoutEffect(() => {
    measureAndSync();
  }, [draft, sessionId, measureAndSync]);

  useEffect(() => {
    const area = textareaRef?.current;
    if (!area) return;
    lastWidth.current = Math.round(area.clientWidth);
    const observer =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver(([entry]) => {
            const width = Math.round(entry?.contentBoxSize?.[0]?.inlineSize ?? area.clientWidth);
            if (width <= 0 || width === lastWidth.current) return;
            lastWidth.current = width;
            measureAndSync(area, true);
          });
    observer?.observe(area);
    return () => {
      observer?.disconnect();
      clearResizing(area);
    };
  }, [textareaRef, measureAndSync, clearResizing]);

  const onInput = (event: ChangeEvent<HTMLTextAreaElement>, before: string) => {
    void before;
    const area = event.currentTarget;
    if (!area.value && !manual.current) {
      lastMeasured.current = {
        sessionId,
        value: '',
        width: Math.round(area.clientWidth),
      };
      if (heightRef.current !== DEFAULT_HEIGHT) {
        heightRef.current = DEFAULT_HEIGHT;
        markResizing(area);
        setHeight(DEFAULT_HEIGHT);
      }
      return;
    }
    measureAndSync(area);
  };
  const sent = () => {
    manual.current = false;
    lastMeasured.current = undefined;
    heightRef.current = DEFAULT_HEIGHT;
    clearResizing();
    setHeight(DEFAULT_HEIGHT);
  };
  const resize = (value: number) => {
    const next = clamp(value);
    manual.current = true;
    lastMeasured.current = undefined;
    heightRef.current = next;
    clearResizing();
    setHeight((current) => (current === next ? current : next));
  };
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    drag.current = { pointerId: event.pointerId, startHeight: height, startY: event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const active = drag.current;
    if (active && active.pointerId === event.pointerId) {
      resize(active.startHeight + active.startY - event.clientY);
    }
  };
  const finish = (event: PointerEvent<HTMLDivElement>) => {
    if (drag.current?.pointerId !== event.pointerId) return;
    drag.current = undefined;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    const step = event.shiftKey ? 32 : 12;
    resize(height + (event.key === 'ArrowUp' ? step : -step));
  };

  return {
    style: { '--composer-editor-height': `${height}px` } as CSSProperties,
    handle: {
      'aria-valuemax': MAX,
      'aria-valuemin': MIN,
      'aria-valuenow': height,
      onPointerDown,
      onPointerMove,
      onPointerCancel: finish,
      onPointerUp: finish,
      onLostPointerCapture: finish,
      onKeyDown,
    },
    onInput,
    sent,
  };
}
