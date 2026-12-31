import { createContext, useEffect, useState, type RefCallback, type RefObject } from 'react';

// Keep motion outside React. The shared observer also avoids forcing layout
// of the off-screen turns that use content-visibility.
export const MessageActionsRef = createContext<RefCallback<HTMLElement> | undefined>(undefined);

function tracker() {
  const rows = new Set<HTMLElement>();
  const visible = new Set<HTMLElement>();
  let observer: IntersectionObserver | undefined;
  let position: { x: number; y: number } | undefined;
  let frame: number | undefined;

  function paint() {
    frame = undefined;
    const point = position;
    const updates: [HTMLElement, string][] = [];
    for (const row of visible) {
      let value = '';
      if (point) {
        const box = row.getBoundingClientRect();
        const dx = Math.max(box.left - point.x, 0, point.x - box.right);
        const dy = Math.max(box.top - point.y, 0, point.y - box.bottom);
        const distance = Math.hypot(dx, dy);
        if (distance < 88 && box.width && box.height) {
          value = String(Math.round((1 - (Math.max(0, distance - 12) / 76) * 0.58) * 100) / 100);
        }
      }
      if (row.style.getPropertyValue('--action-opacity') !== value) updates.push([row, value]);
    }
    for (const [row, value] of updates) row.style.setProperty('--action-opacity', value);
  }
  const schedule = () => {
    if (frame === undefined) frame = requestAnimationFrame(paint);
  };
  const move = (event: PointerEvent) => {
    if (event.pointerType === 'touch') return;
    position = { x: event.clientX, y: event.clientY };
    schedule();
  };
  const clear = () => {
    if (!position) return;
    position = undefined;
    schedule();
  };
  const shifted = () => {
    if (position) schedule();
  };
  const ref: RefCallback<HTMLElement> = (node) => {
    if (!node) return;
    rows.add(node);
    if (observer) observer.observe(node);
    else visible.add(node);
    shifted();
    return () => {
      rows.delete(node);
      visible.delete(node);
      observer?.unobserve?.(node);
    };
  };
  function attach(viewport: HTMLElement) {
    if (typeof IntersectionObserver !== 'undefined') {
      visible.clear();
      observer = new IntersectionObserver(
        (entries) => {
          for (const { target, isIntersecting } of entries) {
            const node = target as HTMLElement;
            if (isIntersecting && rows.has(node)) visible.add(node);
            else {
              visible.delete(node);
              node.style.removeProperty('--action-opacity');
            }
          }
          shifted();
        },
        { root: viewport, rootMargin: '96px 0px' },
      );
      for (const row of rows) observer.observe(row);
    } else for (const row of rows) visible.add(row);
    viewport.addEventListener('pointermove', move, { passive: true });
    viewport.addEventListener('pointerleave', clear);
    viewport.addEventListener('pointercancel', clear);
    viewport.addEventListener('scroll', shifted, { passive: true });
    window.addEventListener('blur', clear);
    window.addEventListener('resize', shifted);
    return () => {
      viewport.removeEventListener('pointermove', move);
      viewport.removeEventListener('pointerleave', clear);
      viewport.removeEventListener('pointercancel', clear);
      viewport.removeEventListener('scroll', shifted);
      window.removeEventListener('blur', clear);
      window.removeEventListener('resize', shifted);
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      position = undefined;
      observer?.disconnect();
      observer = undefined;
      visible.clear();
    };
  }
  return { ref, attach };
}

export function useMessageActions(
  viewport: RefObject<HTMLElement | null>,
  messages: RefObject<HTMLElement | null>,
) {
  const [actions] = useState(tracker);
  useEffect(() => {
    const element = viewport.current ?? messages.current;
    return element ? actions.attach(element) : undefined;
  }, [actions, viewport, messages]);
  return actions.ref;
}
