import {
  useRef,
  useState,
  type ChangeEvent,
  type CSSProperties,
  type KeyboardEvent,
  type PointerEvent,
} from 'react';

const MIN = 54;
const MAX = 260;
const clamp = (value: number) => Math.min(MAX, Math.max(MIN, Math.round(value)));

/** A paste borrows space for this draft until the send is confirmed or the user takes over. */
export function useComposerHeight() {
  const [height, setHeight] = useState(68);
  const restore = useRef<{ height: number; before: string } | 'manual' | undefined>(undefined);
  const drag = useRef<{ pointerId: number; startHeight: number; startY: number } | undefined>(
    undefined,
  );

  const onInput = (event: ChangeEvent<HTMLTextAreaElement>, before: string) => {
    const type = (event.nativeEvent as InputEvent).inputType;
    if (
      type === 'historyUndo' &&
      typeof restore.current === 'object' &&
      (event.currentTarget.value === restore.current.before || !event.currentTarget.value)
    ) {
      sent();
      return;
    }
    if ((type !== 'insertFromPaste' && type !== 'historyRedo') || restore.current !== undefined)
      return;
    // Measure only a completed text paste, after native replacement and soft wrapping.
    const area = event.currentTarget;
    if (!area.clientHeight || area.scrollHeight <= area.clientHeight) return;
    restore.current = { height, before };
    setHeight(MAX);
  };
  const sent = () => {
    if (typeof restore.current === 'object') setHeight(restore.current.height);
    restore.current = undefined;
  };
  const resize = (value: number) => {
    const next = clamp(value);
    if (next === height) return;
    if (restore.current !== undefined) restore.current = 'manual';
    setHeight(next);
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
