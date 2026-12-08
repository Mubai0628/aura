import { afterEach, expect, test, vi } from 'vitest';

import { frameDue, setHighFrameRate } from './frame-rate';

afterEach(() => setHighFrameRate(true));

test('draws at every refresh, and at most 30 times a second once it is turned off', () => {
  expect(frameDue(105.6, 100)).toBe(true);
  setHighFrameRate(false);
  expect(frameDue(105.6, 100)).toBe(false);
  expect(frameDue(132, 100)).toBe(true);
  // The first picture never waits.
  expect(frameDue(5, 0)).toBe(true);
});

test('the choice is there before Core answers the next start', async () => {
  setHighFrameRate(false);
  vi.resetModules();
  const next = await import('./frame-rate');
  expect(next.frameDue(105.6, 100)).toBe(false);
  next.setHighFrameRate(true);
  expect(window.localStorage.getItem('aura.ui.v1.frame-rate')).toBeNull();
});
