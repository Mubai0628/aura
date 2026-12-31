import { act, cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import {
  SPLASH_FILL_MS,
  SPLASH_GIVE_UP_MS,
  SPLASH_INTRO_MS,
  SPLASH_LEAVE_MS,
  SPLASH_LEAVING_EVENT,
  SPLASH_SLOW_MS,
  useStartupSplash,
  type StartupPhase,
} from './startup-splash';

let started = 0;
const now = () => Date.now() - started;

function Host({ phase }: { phase: StartupPhase }) {
  useStartupSplash(phase, now);
  return null;
}

const splash = () => document.getElementById('aura-splash');
const caption = () => document.getElementById('aura-splash-caption')?.textContent;

beforeEach(() => {
  vi.useFakeTimers();
  started = Date.now();
  document.documentElement.classList.remove('aura-app-entering');
  document.body.insertAdjacentHTML(
    'afterbegin',
    '<div id="aura-splash"><div id="aura-splash-icon"></div><div id="aura-splash-caption">正在启动</div></div>',
  );
});
afterEach(() => {
  cleanup();
  splash()?.remove();
  document.documentElement.classList.remove('aura-app-entering');
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test('a fast start marks ready immediately, plays the full intro, fills ink, then leaves', () => {
  const leavingSpy = vi.fn();
  window.addEventListener(SPLASH_LEAVING_EVENT, leavingSpy);
  try {
    vi.advanceTimersByTime(300);
    render(<Host phase="ready" />);
    expect(splash()?.dataset.ready).toBe('true');
    vi.advanceTimersByTime(SPLASH_INTRO_MS - 300 - 1);
    expect(splash()?.classList.contains('is-filling')).toBe(false);
    expect(splash()?.classList.contains('is-leaving')).toBe(false);
    vi.advanceTimersByTime(1);
    expect(splash()?.classList.contains('is-filling')).toBe(true);
    expect(splash()?.classList.contains('is-leaving')).toBe(false);
    expect(leavingSpy).not.toHaveBeenCalled();
    vi.advanceTimersByTime(SPLASH_FILL_MS - 1);
    expect(splash()?.classList.contains('is-leaving')).toBe(false);
    vi.advanceTimersByTime(1);
    expect(splash()?.classList.contains('is-leaving')).toBe(true);
    expect(document.documentElement.classList.contains('aura-app-entering')).toBe(true);
    expect(leavingSpy).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(SPLASH_LEAVE_MS);
    expect(splash()).toBeNull();
    expect(document.documentElement.classList.contains('aura-app-entering')).toBe(false);
  } finally {
    window.removeEventListener(SPLASH_LEAVING_EVENT, leavingSpy);
  }
});

test('a fast start waits for the intro the startup screen began late before filling', () => {
  splash()!.dataset.introEnds = '4200';
  vi.advanceTimersByTime(300);
  render(<Host phase="ready" />);
  vi.advanceTimersByTime(4200 - 300 - 1);
  expect(splash()?.classList.contains('is-filling')).toBe(false);
  vi.advanceTimersByTime(1);
  expect(splash()?.classList.contains('is-filling')).toBe(true);
  expect(splash()?.classList.contains('is-leaving')).toBe(false);
  vi.advanceTimersByTime(SPLASH_FILL_MS);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
});

test('Core ready after the intro starts filling at once, then leaves after fill', () => {
  vi.advanceTimersByTime(5000);
  render(<Host phase="ready" />);
  act(() => undefined);
  vi.advanceTimersByTime(0);
  expect(splash()?.classList.contains('is-filling')).toBe(true);
  expect(splash()?.classList.contains('is-leaving')).toBe(false);
  vi.advanceTimersByTime(SPLASH_FILL_MS);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
});

test('reduced motion skips the ink fill wait and leaves right after intro', () => {
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('reduce') }));
  vi.advanceTimersByTime(SPLASH_INTRO_MS + 100);
  render(<Host phase="ready" />);
  act(() => undefined);
  vi.advanceTimersByTime(0);
  expect(splash()?.classList.contains('is-filling')).toBe(false);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
});

test('a failed start leaves at once, so the reason is on screen', () => {
  vi.advanceTimersByTime(100);
  render(<Host phase="failed" />);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
});

test('a slow start says so, keeps looping, and hands over after the long wait', () => {
  render(<Host phase="waiting" />);
  vi.advanceTimersByTime(SPLASH_SLOW_MS);
  expect(caption()).toBe('启动比平常慢一些，仍在等待 Aura Core');
  expect(splash()?.classList.contains('is-leaving')).toBe(false);
  vi.advanceTimersByTime(SPLASH_GIVE_UP_MS - SPLASH_SLOW_MS);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
});

test('waiting then ready: fills then leaves and the long-wait timer does not fire later', () => {
  const view = render(<Host phase="waiting" />);
  vi.advanceTimersByTime(4000);
  view.rerender(<Host phase="ready" />);
  vi.advanceTimersByTime(0);
  expect(splash()?.classList.contains('is-filling')).toBe(true);
  expect(splash()?.classList.contains('is-leaving')).toBe(false);
  vi.advanceTimersByTime(SPLASH_FILL_MS);
  expect(splash()?.classList.contains('is-leaving')).toBe(true);
  vi.advanceTimersByTime(SPLASH_LEAVE_MS);
  expect(splash()).toBeNull();
  vi.advanceTimersByTime(SPLASH_GIVE_UP_MS);
  expect(splash()).toBeNull();
});

test('without the startup screen (tests, a reload) nothing happens', () => {
  splash()?.remove();
  expect(() => render(<Host phase="ready" />)).not.toThrow();
});
