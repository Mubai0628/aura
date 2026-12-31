import { frameDue } from '../motion/frame-rate';
import { SPLASH_INTRO_MS, SPLASH_LEAVE_MS } from '../startup-splash';
import { createSplashStage } from './splash-stage';

/**
 * Starts the startup wireframe animation as soon as the renderer module graph evaluates.
 * Timing remains owned by `useStartupSplash`: the stage records `data-intro-ends` on its first
 * rendered frame, holds calmly while Core starts slowly, dissolves on exit, and stops once
 * removed from the DOM.
 */
export function startSplashLake(
  doc: Document = document,
  clock: () => number = () => performance.now(),
): void {
  const splash = doc.getElementById('aura-splash');
  const canvas = doc.getElementById('aura-splash-lake');
  const view = doc.defaultView;
  if (!splash || !(canvas instanceof HTMLCanvasElement) || !view) return;
  const stage = createSplashStage(splash, canvas);
  if (!stage) return;
  if (view.matchMedia?.('(prefers-reduced-motion: reduce)').matches) {
    stage.still();
    return;
  }
  let raf = 0;
  let last = 0;
  let begin: number | undefined;
  let prevAt: number | undefined;
  let fillingSince: number | undefined;
  let leavingSince: number | undefined;
  const resize = () => stage.resize();
  const stop = () => {
    view.cancelAnimationFrame(raf);
    raf = 0;
  };
  const end = () => {
    stop();
    view.removeEventListener('resize', resize);
    doc.removeEventListener('visibilitychange', visibility);
  };
  const loop = (now: number) => {
    if (!splash.isConnected) return end();
    raf = view.requestAnimationFrame(loop);
    if (!frameDue(now, last)) return;
    last = now;
    const at = clock();
    if (begin === undefined) {
      begin = at;
      splash.dataset.introEnds = String(Math.round(at + SPLASH_INTRO_MS));
    }
    const dt = prevAt === undefined ? 0 : Math.min(0.05, Math.max(0, (at - prevAt) / 1000));
    prevAt = at;
    if (splash.classList.contains('is-filling')) fillingSince ??= at;
    if (splash.classList.contains('is-leaving')) leavingSince ??= at;
    const fillMs = fillingSince === undefined ? undefined : Math.max(0, at - fillingSince);
    const leave =
      leavingSince === undefined ? 0 : Math.min(1, (at - leavingSince) / SPLASH_LEAVE_MS);
    stage.frame((at - begin) / 1000, dt, leave, fillMs);
  };
  const start = () => {
    if (!splash.isConnected) return end();
    if (!raf && !doc.hidden) raf = view.requestAnimationFrame(loop);
  };
  const visibility = () => (doc.hidden ? stop() : start());
  view.addEventListener('resize', resize);
  doc.addEventListener('visibilitychange', visibility);
  start();
}

startSplashLake();
