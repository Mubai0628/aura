// @vitest-environment node
import { expect, test, vi } from 'vitest';
import { createMainQuitHandler } from './main-shutdown.js';

test('an unrelated quit cannot stop Core during an installer vote', () => {
  const stop = vi.fn();
  const preventDefault = vi.fn();
  const quit = createMainQuitHandler({
    canQuit: () => false,
    stop,
    flush: vi.fn(),
    quit: vi.fn(),
    report: vi.fn(),
  });
  quit({ preventDefault });
  expect(preventDefault).toHaveBeenCalledOnce();
  expect(stop).not.toHaveBeenCalled();
});

test('a repeated quit while the window is saving cannot skip the first flush', async () => {
  const write = Promise.withResolvers<void>();
  const quit = vi.fn();
  const handle = createMainQuitHandler({
    stop: vi.fn(),
    flush: () => write.promise,
    quit,
    report: vi.fn(),
  });
  const preventDefault = vi.fn();
  handle({ preventDefault });
  handle({ preventDefault });
  expect(preventDefault).toHaveBeenCalledTimes(2);
  expect(quit).not.toHaveBeenCalled();
  write.resolve();
  await vi.waitFor(() => expect(quit).toHaveBeenCalledOnce());
  handle({ preventDefault });
  expect(preventDefault).toHaveBeenCalledTimes(2);
});
