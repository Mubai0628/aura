import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { still } from '../motion/still';
import { cornerActions } from './corner-actions';

// Only the inner surface enters the top layer. Its slot keeps the same size and
// the same media element or frame stays alive on both sides of the transition.
export function usePreviewExpansion() {
  const surface = useRef<HTMLSpanElement>(null);
  const [expanded, setExpanded] = useState(false);
  const close = useCallback(() => setExpanded(false), []);
  const toggle = () => setExpanded((value) => !value);
  useLayoutEffect(() => {
    const element = surface.current;
    if (!expanded || !element) return;
    const canvas = element.closest<HTMLElement>('.conversation-canvas') ?? document.documentElement;
    const fit = () => {
      const { left, top, width, height } = canvas.getBoundingClientRect();
      if (!width || !height) return;
      Object.assign(element.style, {
        left: left + 'px',
        top: top + 'px',
        width: width + 'px',
        height: height + 'px',
      });
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) {
        event.preventDefault();
        close();
      }
    };
    element.removeAttribute('data-actions-near');
    fit();
    if (typeof element.showPopover === 'function') element.showPopover();
    else element.removeAttribute('popover');
    const resize = typeof ResizeObserver === 'undefined' ? undefined : new ResizeObserver(fit);
    resize?.observe(canvas);
    window.addEventListener('resize', fit);
    window.addEventListener('keydown', escape);
    return () => {
      resize?.disconnect();
      window.removeEventListener('resize', fit);
      window.removeEventListener('keydown', escape);
      if (
        element.isConnected &&
        typeof element.hidePopover === 'function' &&
        element.matches(':popover-open')
      )
        element.hidePopover();
      element.removeAttribute('data-actions-near');
      for (const key of ['left', 'top', 'width', 'height']) element.style.removeProperty(key);
      if (element.isConnected && !still()) {
        element.animate?.(
          [
            { opacity: 0.72, transform: 'scale(1.012)' },
            { opacity: 1, transform: 'none' },
          ],
          { duration: 140, easing: 'ease-out' },
        );
      }
    };
  }, [expanded, close]);
  return {
    expanded,
    toggle,
    close,
    label: expanded ? '还原预览' : '放大会话区预览',
    surface: {
      ref: surface,
      className: 'message-preview',
      popover: expanded ? ('manual' as const) : undefined,
      ...cornerActions,
    },
  };
}
