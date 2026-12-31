import { afterEach, expect, test } from 'vitest';
import {
  clearSessionViewportMemory,
  readSessionViewportMemory,
  writeSessionViewportMemory,
} from './session-viewport-memory';

afterEach(() => {
  clearSessionViewportMemory();
});

test('stores and restores viewport memory per session within the same runtime', () => {
  writeSessionViewportMemory('ses_1', {
    runtimeInstanceId: 'rt_1',
    following: false,
    anchorTurnId: 'turn_12',
    anchorViewportOffset: 24,
    scrollTop: 840,
  });

  expect(readSessionViewportMemory('ses_1', 'rt_1')).toEqual({
    runtimeInstanceId: 'rt_1',
    following: false,
    anchorTurnId: 'turn_12',
    anchorViewportOffset: 24,
    scrollTop: 840,
  });

  // A new Core runtime instance clears the stale entry so restarts open at the bottom.
  expect(readSessionViewportMemory('ses_1', 'rt_2')).toBeUndefined();
  expect(readSessionViewportMemory('ses_1', 'rt_1')).toBeUndefined();
});

test('evicts the least recently used session beyond 40 entries', () => {
  for (let i = 0; i < 40; i += 1) {
    writeSessionViewportMemory(`ses_${i}`, {
      runtimeInstanceId: 'rt_1',
      following: false,
      anchorTurnId: `t_${i}`,
      anchorViewportOffset: 0,
      scrollTop: i * 10,
    });
  }
  // Touch ses_0 so ses_1 becomes the oldest entry.
  expect(readSessionViewportMemory('ses_0', 'rt_1')?.anchorTurnId).toBe('t_0');
  writeSessionViewportMemory('ses_40', {
    runtimeInstanceId: 'rt_1',
    following: false,
    anchorTurnId: 't_40',
    anchorViewportOffset: 0,
    scrollTop: 400,
  });
  expect(readSessionViewportMemory('ses_0', 'rt_1')).toBeDefined();
  expect(readSessionViewportMemory('ses_1', 'rt_1')).toBeUndefined();
  expect(readSessionViewportMemory('ses_40', 'rt_1')).toBeDefined();
});
