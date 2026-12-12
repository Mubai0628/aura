import { useEffect, useState, type RefObject } from 'react';

// A fast trip up and back shouldn't restart page scripts. Bound both the time
// and the number of distant frames across the conversation.
const parked = new Set<() => void>();
const RETAIN_MS = 12000;
const MAX_PARKED = 4;

export function useNearbyPage(
  slot: RefObject<HTMLElement | null>,
  enabled: boolean,
  expanded: boolean,
) {
  const [active, setActive] = useState(() => typeof IntersectionObserver === 'undefined');
  useEffect(() => {
    const node = slot.current;
    if (!node || !enabled || expanded || typeof IntersectionObserver === 'undefined') return;
    let timer: number | undefined;
    function cancel() {
      window.clearTimeout(timer);
      parked.delete(release);
    }
    function release() {
      cancel();
      setActive(false);
    }
    const observer = new IntersectionObserver(
      ([entry]) => {
        cancel();
        if (entry?.isIntersecting) {
          setActive(true);
        } else if (active) {
          timer = window.setTimeout(release, RETAIN_MS);
          parked.add(release);
          if (parked.size > MAX_PARKED) parked.values().next().value?.();
        }
      },
      { root: node.closest('.conversation-scroll'), rootMargin: '480px 0px' },
    );
    observer.observe(node);
    return () => {
      observer.disconnect();
      cancel();
    };
  }, [enabled, expanded, active, slot]);
  return active || expanded;
}
