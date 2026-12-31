import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { radialRadius, resetViewTransitionsForTests, runViewTransition } from './view-transition';

interface MockVt {
  ready: Promise<void>;
  finished: Promise<void>;
  skipTransition: ReturnType<typeof vi.fn>;
  resolveFinished: () => void;
  rejectFinished: (reason?: unknown) => void;
}

function createMockVt(): MockVt {
  let resolveFinished!: () => void;
  let rejectFinished!: (reason?: unknown) => void;
  const finished = new Promise<void>((resolve, reject) => {
    resolveFinished = resolve;
    rejectFinished = reject;
  });
  return {
    ready: Promise.resolve(),
    finished,
    skipTransition: vi.fn(),
    resolveFinished,
    rejectFinished,
  };
}

function installStartViewTransition(queue: MockVt[]) {
  const start = vi.fn((update: () => void) => {
    update();
    const vt = queue.shift() ?? createMockVt();
    return vt;
  });
  Object.defineProperty(document, 'startViewTransition', {
    configurable: true,
    value: start,
  });
  return start;
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  Object.defineProperty(window, 'innerWidth', { configurable: true, value: 1200 });
  Object.defineProperty(window, 'innerHeight', { configurable: true, value: 800 });
  document.body.innerHTML = '';
});

afterEach(() => {
  resetViewTransitionsForTests();
  Reflect.deleteProperty(document, 'startViewTransition');
  vi.unstubAllGlobals();
  document.body.innerHTML = '';
});

test('screen-radial sets origin and radius from trigger button and cleans up after finish', async () => {
  const vt = createMockVt();
  const start = installStartViewTransition([vt]);
  const btn = document.createElement('button');
  btn.className = 'settings-link';
  btn.getBoundingClientRect = () =>
    ({ left: 20, top: 740, width: 160, height: 40, right: 180, bottom: 780 }) as DOMRect;
  document.body.appendChild(btn);

  let updated = false;
  runViewTransition(
    'screen-radial',
    () => {
      updated = true;
    },
    { trigger: btn },
  );

  expect(start).toHaveBeenCalledTimes(1);
  expect(updated).toBe(true);
  expect(document.documentElement.dataset.vt).toBe('screen-radial');
  expect(document.documentElement.style.getPropertyValue('--vt-x')).toBe('100px');
  expect(document.documentElement.style.getPropertyValue('--vt-y')).toBe('760px');
  expect(document.documentElement.style.getPropertyValue('--vt-r')).toBe(
    `${radialRadius({ x: 100, y: 760 }, 1200, 800, 16)}px`,
  );

  vt.resolveFinished();
  await vt.finished;
  expect(document.documentElement.dataset.vt).toBeUndefined();
  expect(document.documentElement.style.getPropertyValue('--vt-x')).toBe('');
  expect(document.documentElement.style.getPropertyValue('--vt-y')).toBe('');
  expect(document.documentElement.style.getPropertyValue('--vt-r')).toBe('');
});

test('screen-radial falls back to fallbackSelector and cleans up on rejection', async () => {
  const vt = createMockVt();
  installStartViewTransition([vt]);
  const back = document.createElement('button');
  back.className = 'settings-back-button';
  back.getBoundingClientRect = () =>
    ({ left: 10, top: 10, width: 80, height: 30, right: 90, bottom: 40 }) as DOMRect;
  document.body.appendChild(back);

  runViewTransition('screen-radial', () => undefined, {
    fallbackSelector: '.settings-back-button',
  });

  expect(document.documentElement.style.getPropertyValue('--vt-x')).toBe('50px');
  expect(document.documentElement.style.getPropertyValue('--vt-y')).toBe('25px');

  vt.rejectFinished(new Error('skipped'));
  await vt.finished.catch(() => undefined);
  await Promise.resolve();
  expect(document.documentElement.dataset.vt).toBeUndefined();
  expect(document.documentElement.style.getPropertyValue('--vt-r')).toBe('');
});

test('session-wave and subagent-back set data-vt without radial vars', async () => {
  for (const kind of ['session-wave', 'subagent-back'] as const) {
    const vt = createMockVt();
    installStartViewTransition([vt]);
    runViewTransition(kind, () => undefined);
    expect(document.documentElement.dataset.vt).toBe(kind);
    expect(document.documentElement.style.getPropertyValue('--vt-x')).toBe('');
    vt.resolveFinished();
    await vt.finished;
    expect(document.documentElement.dataset.vt).toBeUndefined();
    expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(0);
  }
});

test('session-wave mounts wave veil with stage width and cleans up on finish, reject, skip, and reset', async () => {
  const shell = document.createElement('div');
  shell.className = 'workspace-shell';
  const main = document.createElement('div');
  main.className = 'workspace-main';
  main.getBoundingClientRect = () =>
    ({ left: 260, top: 0, width: 940, height: 800, right: 1200, bottom: 800 }) as DOMRect;
  shell.appendChild(main);
  document.body.appendChild(shell);

  const vt1 = createMockVt();
  installStartViewTransition([vt1]);
  runViewTransition('session-wave', () => undefined);
  expect(document.documentElement.style.getPropertyValue('--vt-stage-w')).toBe('940px');
  const veil = document.querySelector<HTMLElement>('.vt-wave-veil');
  expect(veil).not.toBeNull();
  expect(veil?.style.left).toBe('260px');
  expect(veil?.style.height).toBe('800px');
  vt1.resolveFinished();
  await vt1.finished;
  expect(document.documentElement.style.getPropertyValue('--vt-stage-w')).toBe('');
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(0);

  const vt2 = createMockVt();
  installStartViewTransition([vt2]);
  runViewTransition('session-wave', () => undefined);
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(1);
  vt2.rejectFinished(new Error('aborted'));
  await vt2.finished.catch(() => undefined);
  await Promise.resolve();
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(0);

  const vt3 = createMockVt();
  const vt4 = createMockVt();
  installStartViewTransition([vt3, vt4]);
  runViewTransition('session-wave', () => undefined);
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(1);
  runViewTransition('screen-radial', () => undefined);
  expect(vt3.skipTransition).toHaveBeenCalledTimes(1);
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(0);
  expect(document.documentElement.style.getPropertyValue('--vt-stage-w')).toBe('');
  vt4.resolveFinished();
  await vt4.finished;

  const vt5 = createMockVt();
  installStartViewTransition([vt5]);
  runViewTransition('session-wave', () => undefined);
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(1);
  resetViewTransitionsForTests();
  expect(document.querySelectorAll('.vt-wave-veil')).toHaveLength(0);
  expect(document.documentElement.style.getPropertyValue('--vt-stage-w')).toBe('');
});

test('rapid transitions skip the previous transition and preserve only the latest data-vt', async () => {
  const first = createMockVt();
  const second = createMockVt();
  installStartViewTransition([first, second]);

  runViewTransition('session-wave', () => undefined);
  runViewTransition('screen-radial', () => undefined);

  expect(first.skipTransition).toHaveBeenCalledTimes(1);
  expect(document.documentElement.dataset.vt).toBe('screen-radial');

  first.resolveFinished();
  await first.finished;
  expect(document.documentElement.dataset.vt).toBe('screen-radial');

  second.resolveFinished();
  await second.finished;
  expect(document.documentElement.dataset.vt).toBeUndefined();
});

test('skips startViewTransition when reduced motion is enabled or API is unavailable', () => {
  const vt = createMockVt();
  const start = installStartViewTransition([vt]);
  vi.stubGlobal('matchMedia', () => ({ matches: true }));

  let ran = 0;
  runViewTransition('screen-radial', () => {
    ran += 1;
  });
  expect(ran).toBe(1);
  expect(start).not.toHaveBeenCalled();
  expect(document.documentElement.dataset.vt).toBeUndefined();

  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  Reflect.deleteProperty(document, 'startViewTransition');
  runViewTransition('session-wave', () => {
    ran += 1;
  });
  expect(ran).toBe(2);
  expect(document.documentElement.dataset.vt).toBeUndefined();
});
