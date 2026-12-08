import { afterEach, expect, test, vi } from 'vitest';
import { loadFontsWhenIdle } from './load-fonts';

afterEach(() => {
  vi.unstubAllGlobals();
  Reflect.deleteProperty(document, 'fonts');
  document.body.replaceChildren();
});

test('the faces are decoded one by one, then each weight and size is kept, unseen', async () => {
  const idle: (() => void)[] = [];
  vi.stubGlobal('requestIdleCallback', (work: () => void) => idle.push(work));
  const face = (family: string, status = 'unloaded') => ({
    family,
    status,
    load: vi.fn().mockRejectedValue(new Error('missing')),
  });
  const faces = [face('Inter Variable'), face('Noto Serif SC Variable'), face('Ready', 'loaded')];
  Object.defineProperty(document, 'fonts', { configurable: true, value: faces });
  loadFontsWhenIdle();
  const kept = () => document.querySelectorAll('[data-kept-fonts] span').length;
  idle.shift()!();
  expect(faces.map(({ load }) => load.mock.calls.length)).toEqual([1, 0, 0]);
  await vi.waitFor(() => expect(idle).toHaveLength(1));
  idle.shift()!();
  expect(kept()).toBe(0);
  // One at a time: setting one up can take most of a frame.
  idle.shift()!();
  expect(kept()).toBe(1);
  while (idle.length) idle.shift()!();
  expect(kept()).toBeGreaterThan(15);
  const holder = document.querySelector<HTMLElement>('[data-kept-fonts]')!;
  expect(holder.ariaHidden).toBe('true');
  expect(holder.style.visibility).toBe('hidden');
});
