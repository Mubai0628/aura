import { flushSync } from 'react-dom';
import { still } from './still';

export type ViewTransitionKind = 'screen-radial' | 'session-wave' | 'subagent-back';

export interface ViewTransitionOrigin {
  x: number;
  y: number;
}

export interface ViewTransitionOptions {
  origin?: ViewTransitionOrigin | undefined;
  trigger?: Element | null | undefined;
  fallbackSelector?: string | undefined;
}

interface ViewTransitionLike {
  ready: Promise<void>;
  finished: Promise<void>;
  skipTransition(): void;
}

type DocumentWithViewTransition = Document & {
  startViewTransition?: ((update: () => void) => ViewTransitionLike) | undefined;
};

let seq = 0;
let activeTransition: { id: number; vt: ViewTransitionLike } | undefined;

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

const finiteOrigin = (origin?: ViewTransitionOrigin): ViewTransitionOrigin | undefined =>
  origin && Number.isFinite(origin.x) && Number.isFinite(origin.y) ? origin : undefined;

export function originFromElement(
  element: Element | null | undefined,
): ViewTransitionOrigin | undefined {
  if (!element || typeof element.getBoundingClientRect !== 'function') return undefined;
  const rect = element.getBoundingClientRect();
  if (!(rect.width > 0 && rect.height > 0)) return undefined;
  const width = window.innerWidth || document.documentElement.clientWidth || 1;
  const height = window.innerHeight || document.documentElement.clientHeight || 1;
  return {
    x: Math.round(clamp(rect.left + rect.width / 2, 0, width)),
    y: Math.round(clamp(rect.top + rect.height / 2, 0, height)),
  };
}

export function resolveRadialOrigin(options?: ViewTransitionOptions): ViewTransitionOrigin {
  const explicit = finiteOrigin(options?.origin);
  if (explicit) return explicit;
  const trigger = originFromElement(options?.trigger);
  if (trigger) return trigger;
  const focused = originFromElement(document.activeElement?.closest('button, [role="button"], a'));
  if (focused) return focused;
  if (options?.fallbackSelector) {
    const fallback = originFromElement(document.querySelector(options.fallbackSelector));
    if (fallback) return fallback;
  }
  const width = window.innerWidth || document.documentElement.clientWidth || 1280;
  const height = window.innerHeight || document.documentElement.clientHeight || 800;
  return { x: Math.round(width / 2), y: Math.round(height / 2) };
}

const WORKSPACE_STAGE_SELECTOR =
  '.workspace-shell > :not(.left-pane-slot, .left-panel-resizer, .left-sidebar-reopen)';
const WAVE_VEIL_CLASS = 'vt-wave-veil';
const WAVE_VEIL_SVG =
  '<svg viewBox="0 0 280 100" preserveAspectRatio="none" xmlns="http://www.w3.org/2000/svg">' +
  '<defs>' +
  '<linearGradient id="vt-wave-mist-g" x1="0" y1="0" x2="1" y2="0">' +
  '<stop offset="0%" stop-color="var(--surface)" stop-opacity="0"/>' +
  '<stop offset="24%" stop-color="#dcecf8" stop-opacity="0.22"/>' +
  '<stop offset="50%" stop-color="var(--surface)" stop-opacity="0.88"/>' +
  '<stop offset="74%" stop-color="#dcecf8" stop-opacity="0.26"/>' +
  '<stop offset="100%" stop-color="var(--surface)" stop-opacity="0"/>' +
  '</linearGradient>' +
  '<linearGradient id="vt-wave-light-g" x1="0" y1="0" x2="1" y2="0">' +
  '<stop offset="0%" stop-color="#ffffff" stop-opacity="0"/>' +
  '<stop offset="38%" stop-color="#eef6fc" stop-opacity="0.55"/>' +
  '<stop offset="54%" stop-color="#ffffff" stop-opacity="0.95"/>' +
  '<stop offset="72%" stop-color="#d8eaf8" stop-opacity="0.32"/>' +
  '<stop offset="100%" stop-color="#ffffff" stop-opacity="0"/>' +
  '</linearGradient>' +
  '</defs>' +
  // Centerline matches the S-wave clip-path offsets (+24, -24, +28, -26, +24, -20, +16) around x=140.
  '<path class="vt-wave-veil-mist" fill="url(#vt-wave-mist-g)" d="M276 0L228 16L280 34L226 52L276 70L232 86L268 100H44L8 86L52 70L2 52L56 34L4 16L52 0Z"/>' +
  '<path class="vt-wave-veil-light" fill="url(#vt-wave-light-g)" d="M206 0L158 16L210 34L156 52L206 70L162 86L198 100H122L86 86L130 70L80 52L134 34L82 16L130 0Z"/>' +
  '</svg>';

export function canRunViewTransition(): boolean {
  const doc = document as DocumentWithViewTransition;
  return typeof doc.startViewTransition === 'function' && !still();
}

export function radialRadius(
  origin: ViewTransitionOrigin,
  width: number,
  height: number,
  featherPx = 16,
): number {
  const dx = Math.max(Math.abs(origin.x), Math.abs(width - origin.x));
  const dy = Math.max(Math.abs(origin.y), Math.abs(height - origin.y));
  return Math.ceil(Math.hypot(dx, dy)) + featherPx;
}

function removeWaveVeil(): void {
  const veils = document.querySelectorAll(`.${WAVE_VEIL_CLASS}`);
  for (const veil of veils) veil.remove();
}

function mountWaveVeil(rect: DOMRect): void {
  removeWaveVeil();
  if (!document.body || !(rect.width > 0 && rect.height > 0)) return;
  const veil = document.createElement('div');
  veil.className = WAVE_VEIL_CLASS;
  veil.setAttribute('aria-hidden', 'true');
  veil.style.left = `${Math.round(rect.left)}px`;
  veil.style.top = `${Math.round(rect.top)}px`;
  veil.style.height = `${Math.round(rect.height)}px`;
  veil.innerHTML = WAVE_VEIL_SVG;
  document.body.appendChild(veil);
}

function clearTransitionRoot(): void {
  const root = document.documentElement;
  delete root.dataset.vt;
  root.style.removeProperty('--vt-x');
  root.style.removeProperty('--vt-y');
  root.style.removeProperty('--vt-r');
  root.style.removeProperty('--vt-stage-w');
  removeWaveVeil();
}

export function runViewTransition(
  kind: ViewTransitionKind,
  update: () => void,
  options?: ViewTransitionOptions,
): void {
  const doc = document as DocumentWithViewTransition;
  if (!canRunViewTransition()) {
    update();
    return;
  }

  if (activeTransition) {
    const previous = activeTransition.vt;
    activeTransition = undefined;
    removeWaveVeil();
    try {
      previous.skipTransition();
    } catch {
      // An already-finished or aborted transition can safely be ignored.
    }
  }

  const root = document.documentElement;
  root.dataset.vt = kind;
  let stageRect: DOMRect | undefined;
  if (kind === 'screen-radial') {
    const origin = resolveRadialOrigin(options);
    const width = window.innerWidth || root.clientWidth || 1280;
    const height = window.innerHeight || root.clientHeight || 800;
    const radius = radialRadius(origin, width, height, 16);
    root.style.setProperty('--vt-x', `${origin.x}px`);
    root.style.setProperty('--vt-y', `${origin.y}px`);
    root.style.setProperty('--vt-r', `${radius}px`);
    root.style.removeProperty('--vt-stage-w');
  } else if (kind === 'session-wave') {
    root.style.removeProperty('--vt-x');
    root.style.removeProperty('--vt-y');
    root.style.removeProperty('--vt-r');
    const stageEl = document.querySelector(WORKSPACE_STAGE_SELECTOR);
    const rect = stageEl?.getBoundingClientRect();
    if (rect && rect.width > 0 && rect.height > 0) {
      stageRect = rect;
      root.style.setProperty('--vt-stage-w', `${Math.round(rect.width)}px`);
    } else {
      root.style.removeProperty('--vt-stage-w');
    }
  } else {
    root.style.removeProperty('--vt-x');
    root.style.removeProperty('--vt-y');
    root.style.removeProperty('--vt-r');
    root.style.removeProperty('--vt-stage-w');
  }

  const id = ++seq;
  const cleanup = () => {
    if (activeTransition?.id === id) {
      activeTransition = undefined;
      clearTransitionRoot();
    }
  };

  try {
    const vt = doc.startViewTransition(() => {
      flushSync(update);
      if (kind === 'session-wave' && stageRect) {
        mountWaveVeil(stageRect);
      }
    });
    activeTransition = { id, vt };
    void vt.ready.catch(() => undefined);
    void vt.finished.then(cleanup, cleanup);
  } catch {
    activeTransition = undefined;
    clearTransitionRoot();
    update();
  }
}

export function resetViewTransitionsForTests(): void {
  if (activeTransition) {
    try {
      activeTransition.vt.skipTransition();
    } catch {
      // Ignore during test teardown.
    }
    activeTransition = undefined;
  }
  clearTransitionRoot();
}
