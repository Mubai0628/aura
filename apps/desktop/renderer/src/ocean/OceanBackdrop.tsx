import type { BackgroundMotion } from '@aura/contracts/generated';
import { useEffect, useRef } from 'react';
import { frameDue } from '../motion/frame-rate';
import { SPLASH_LEAVING_EVENT } from '../startup-splash';
import { useUiSettings } from '../ui-settings-store';
import { createOcean } from './ocean-scene';
import './ocean.css';

/**
 * Pixel wind field behind the empty conversation: crisp quantized ink streams deflect around the
 * title and composer while a radial haze preserves contrast. Motion pauses when hidden, disabled
 * in 设置 → 通用 → 背景动画, or when reduced motion is requested.
 */
export function OceanBackdrop() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const chosen = useUiSettings().settings.background_motion ?? 'system';
  // Set by the drawing effect so a setting arriving later updates motion without resetting streams.
  const choose = useRef<(motion: BackgroundMotion) => void>(undefined);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const body = canvas.closest('.new-session-body');
    const welcome = body?.querySelector<HTMLElement>('.new-session-welcome');
    const composer = body?.querySelector<HTMLElement>('.new-session-composer');
    const scene = createOcean(canvas, { welcome, composer });
    if (!scene) return;
    // Track live changes to the OS reduced-motion preference.
    const lessMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    let motion: BackgroundMotion = 'system';
    const still = () => motion === 'off' || (motion === 'system' && (lessMotion?.matches ?? false));
    let raf = 0;
    let last = 0;
    const loop = (now: number) => {
      raf = window.requestAnimationFrame(loop);
      if (!frameDue(now, last)) return;
      const dt = last ? Math.min(0.1, (now - last) / 1000) : 0;
      last = now;
      scene.frame(dt);
    };
    const start = () => {
      if (raf || still() || document.hidden) return;
      last = 0;
      raf = window.requestAnimationFrame(loop);
    };
    const stop = () => {
      window.cancelAnimationFrame(raf);
      raf = 0;
    };
    const visibility = () => (document.hidden ? stop() : start());
    const follow = () => (still() ? stop() : start());
    choose.current = (next) => {
      motion = next;
      follow();
    };
    const resized = new ResizeObserver(() => {
      scene.resize();
      scene.frame(0);
    });
    const where = (event: PointerEvent | MouseEvent) => {
      const box = canvas.getBoundingClientRect();
      return { x: event.clientX - box.left, y: event.clientY - box.top };
    };
    const moved = (event: PointerEvent) => scene.pointer(where(event));
    const left = () => scene.pointer(undefined);
    const poked = (event: MouseEvent) => scene.poke(where(event));
    const onSplashLeaving = (event: Event) => {
      if (still()) return;
      const detail = (event as CustomEvent<{ x: number; y: number } | undefined>).detail;
      scene.triggerEntranceGust(detail);
    };
    resized.observe(canvas);
    if (welcome) resized.observe(welcome);
    if (composer) resized.observe(composer);
    document.addEventListener('visibilitychange', visibility);
    lessMotion?.addEventListener('change', follow);
    window.addEventListener(SPLASH_LEAVING_EVENT, onSplashLeaving);
    canvas.addEventListener('pointermove', moved);
    canvas.addEventListener('pointerleave', left);
    canvas.addEventListener('click', poked);
    scene.frame(0);
    start();
    return () => {
      choose.current = undefined;
      stop();
      resized.disconnect();
      document.removeEventListener('visibilitychange', visibility);
      lessMotion?.removeEventListener('change', follow);
      window.removeEventListener(SPLASH_LEAVING_EVENT, onSplashLeaving);
      canvas.removeEventListener('pointermove', moved);
      canvas.removeEventListener('pointerleave', left);
      canvas.removeEventListener('click', poked);
    };
  }, []);

  useEffect(() => {
    choose.current?.(chosen);
  }, [chosen]);

  return (
    <div aria-hidden="true" className="ocean-backdrop">
      <canvas className="ocean-canvas" ref={canvasRef} />
      <div className="ocean-haze" />
    </div>
  );
}
