import { useLayoutEffect, type RefObject } from 'react';

/** Keep the last message clear of the floating composer, including during
 * height transitions. The scroll viewport and dock are absolute siblings:
 * changing the viewport's bottom padding cannot resize the measured dock.
 */
export function useComposerDockClearance(
  dockRef: RefObject<HTMLDivElement | null>,
  viewportRef: RefObject<HTMLDivElement | null>,
) {
  useLayoutEffect(() => {
    const dock = dockRef.current;
    const viewport = viewportRef.current;
    if (!dock || !viewport) return;
    const property = '--conversation-dock-clearance';
    let applied = 0;
    const reserve = (height: number) => {
      const next = Math.ceil(height);
      if (next <= 0 || next === applied) return;
      const value = `${next}px`;
      if (viewport.style.getPropertyValue(property) === value) {
        applied = next;
        return;
      }
      applied = next;
      viewport.style.setProperty(property, value);
    };
    const measure = () => reserve(dock.getBoundingClientRect().height);
    measure();
    // ResizeObserver already runs before paint. Deferring through another
    // frame and a React render lets fast resizing outrun the reserved space.
    if (typeof ResizeObserver !== 'undefined') {
      const observer = new ResizeObserver(([entry]) => {
        const size = entry?.borderBoxSize?.[0];
        if (size) reserve(size.blockSize);
        else measure();
      });
      observer.observe(dock, { box: 'border-box' });
      return () => {
        observer.disconnect();
        viewport.style.removeProperty(property);
      };
    }
    const changes = new MutationObserver(measure);
    changes.observe(dock, { childList: true, attributes: true, subtree: true });
    window.addEventListener('resize', measure);
    return () => {
      changes.disconnect();
      window.removeEventListener('resize', measure);
      viewport.style.removeProperty(property);
    };
  }, [dockRef, viewportRef]);
}
