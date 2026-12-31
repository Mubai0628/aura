import { useEffect } from 'react';

/**
 * Duration of the splash intro from the first rendered frame: icon contour trace, wireframe
 * scale-up with wide diagonal obsidian sheen sweep, and staggered geometric wordmark reveal.
 */
export const SPLASH_INTRO_MS = 3460;
/** Diagonal internal ink-fill duration once Core is ready, before handing off to the workspace. */
export const SPLASH_FILL_MS = 780;
/** Exit handoff duration: splash fades while empty conversation elements settle in place. */
export const SPLASH_LEAVE_MS = 580;
/** After this the caption notes that startup is taking longer than usual. */
export const SPLASH_SLOW_MS = 6500;
/** After this the splash steps aside so the app's own status and recovery remain reachable. */
export const SPLASH_GIVE_UP_MS = 20_000;
/** Window event fired as the splash begins leaving, carrying the icon center in viewport coords. */
export const SPLASH_LEAVING_EVENT = 'aura:splash-leaving';

export type StartupPhase = 'waiting' | 'ready' | 'failed';

const clock = () => performance.now();

/**
 * Coordinates the static startup screen from index.html with Core startup readiness.
 *
 * A fast start still plays the full intro while keeping the waiting indicator hidden via
 * `dataset.ready = 'true'`, then fills the wireframe icon with ink before leaving. A slow start
 * keeps looping until Core is ready or `SPLASH_GIVE_UP_MS` elapses; failures leave immediately so
 * diagnostics stay visible.
 */
export function useStartupSplash(phase: StartupPhase, now: () => number = clock) {
  useEffect(() => {
    const splash = document.getElementById('aura-splash');
    if (
      !splash ||
      splash.dataset.leaving === 'true' ||
      (phase !== 'failed' && splash.dataset.filling === 'true')
    ) {
      return;
    }
    const timers: number[] = [];
    const leave = () => {
      if (splash.dataset.leaving === 'true') return;
      splash.dataset.leaving = 'true';
      const icon = document.getElementById('aura-splash-icon');
      const rect = icon?.getBoundingClientRect();
      const x = rect && rect.width > 0 ? rect.left + rect.width * 0.5 : window.innerWidth * 0.5;
      const y = rect && rect.height > 0 ? rect.top + rect.height * 0.5 : window.innerHeight * 0.44;
      splash.classList.add('is-leaving');
      document.documentElement.classList.add('aura-app-entering');
      window.dispatchEvent(new CustomEvent(SPLASH_LEAVING_EVENT, { detail: { x, y } }));
      timers.push(
        window.setTimeout(() => {
          document.documentElement.classList.remove('aura-app-entering');
          splash.remove();
        }, SPLASH_LEAVE_MS),
      );
    };
    const beginFill = () => {
      if (splash.dataset.filling === 'true' || splash.dataset.leaving === 'true') return;
      if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) {
        leave();
        return;
      }
      splash.dataset.filling = 'true';
      splash.classList.add('is-filling');
      timers.push(window.setTimeout(leave, SPLASH_FILL_MS));
    };
    const elapsed = now();
    if (phase === 'waiting') {
      const caption = document.getElementById('aura-splash-caption');
      timers.push(
        window.setTimeout(
          () => {
            if (caption) caption.textContent = '启动比平常慢一些，仍在等待 Aura Core';
          },
          Math.max(0, SPLASH_SLOW_MS - elapsed),
        ),
        window.setTimeout(leave, Math.max(0, SPLASH_GIVE_UP_MS - elapsed)),
      );
    } else if (phase === 'ready') {
      splash.dataset.ready = 'true';
      const introEnds = Number(splash.dataset.introEnds) || SPLASH_INTRO_MS;
      timers.push(window.setTimeout(beginFill, Math.max(0, introEnds - elapsed)));
    } else {
      leave();
    }
    return () => {
      // Once filling or leaving has begun, keep its timers alive so the handoff completes cleanly.
      for (const timer of timers) {
        if (splash.dataset.filling !== 'true' && splash.dataset.leaving !== 'true') {
          window.clearTimeout(timer);
        }
      }
    };
  }, [phase, now]);
}
