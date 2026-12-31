// @vitest-environment node
import { afterEach, expect, test, vi } from 'vitest';
import {
  ExitCoordinator,
  parseRequest,
  type ExitPorts,
  type Participant,
  type Request,
} from './coordination.js';

afterEach(() => vi.useRealTimers());

const first = 'a'.repeat(32);
const second = 'b'.repeat(32);
const request = (phase: Request['phase'], id = first): Request => ({
  phase,
  id,
  version: '0.4.3',
  action: 'repair',
});

function fixture() {
  const calls: string[] = [];
  const windows = ['one', 'two'].map((key): Participant => ({
    key,
    approve: vi.fn(async () => {
      calls.push('approve ' + key);
      return true;
    }),
    ask: vi.fn(async ({ phase }) => {
      calls.push(phase + ' ' + key);
      return { result: 'ok' as const, drafts: 1 };
    }),
    resume: vi.fn(() => {
      calls.push('resume ' + key);
    }),
  }));
  const ports: ExitPorts = {
    windows: () => windows.map((entry) => ({ ...entry })),
    core: vi.fn(async (_id, step) => {
      calls.push('core ' + step);
      return { result: 'ok' as const, work: 0, waiting: 2 };
    }),
    browser: vi.fn(async () => {
      calls.push('browser');
    }),
    flush: vi.fn(async () => {
      calls.push('flush');
    }),
    finish: vi.fn(async () => {
      calls.push('finish');
    }),
    quit: vi.fn(() => calls.push('quit')),
    log: vi.fn(),
  };
  return { coordinator: new ExitCoordinator(ports), ports, calls, windows };
}

test('one window declining prevents every save and resumes the whole group', async () => {
  const { coordinator, ports, windows } = fixture();
  vi.mocked(windows[1]!.approve).mockResolvedValue(false);
  expect(await coordinator.request(request('inspect'))).toEqual({
    result: 'ok',
    windows: 2,
    work: 0,
    waiting: 2,
    drafts: 2,
  });
  expect((await coordinator.request(request('intent'))).result).toBe('cancelled');
  for (const window of windows) {
    expect(window.resume).toHaveBeenCalledWith(first);
    expect(window.ask).not.toHaveBeenCalledWith(
      expect.objectContaining({ phase: 'save' }),
      expect.anything(),
    );
  }
  expect(ports.core).toHaveBeenLastCalledWith(first, 'abort');
  expect(ports.quit).not.toHaveBeenCalled();
  expect(coordinator.preparing).toBe(false);
});

test('browser save refusal can be retried with fresh consent, and commit waits for Core exit', async () => {
  const { coordinator, ports, calls } = fixture();
  vi.mocked(ports.browser).mockRejectedValueOnce(new Error('page veto'));
  await coordinator.request(request('inspect'));
  await coordinator.request(request('intent'));
  expect((await coordinator.request(request('save'))).result).toBe('browser');
  expect(ports.quit).not.toHaveBeenCalled();
  expect(ports.finish).not.toHaveBeenCalled();
  expect((await coordinator.request(request('commit'))).result).toBe('browser');
  calls.length = 0;
  await coordinator.request(request('inspect', second));
  await coordinator.request(request('intent', second));
  const saved = coordinator.request(request('save', second));
  expect(coordinator.request(request('save', second))).toBe(saved);
  await saved;
  expect(ports.quit).not.toHaveBeenCalled();
  const finish = Promise.withResolvers<void>();
  vi.mocked(ports.finish).mockImplementationOnce(async () => {
    calls.push('finish');
    return finish.promise;
  });
  const commit = coordinator.request(request('commit', second));
  await vi.waitFor(() => expect(ports.finish).toHaveBeenCalledOnce());
  expect(ports.quit).not.toHaveBeenCalled();
  finish.resolve();
  expect((await commit).result).toBe('ok');
  expect(calls).toEqual([
    'core inspect',
    'inspect one',
    'inspect two',
    'core begin',
    'intent one',
    'intent two',
    'approve one',
    'approve two',
    'save one',
    'save two',
    'core seal',
    'seal one',
    'seal two',
    'browser',
    'flush',
    'core commit',
    'finish',
    'quit',
  ]);
  await coordinator.request(request('commit', second));
  expect(ports.quit).toHaveBeenCalledOnce();
});

test('a competing request, a changed window generation and out-of-order commit cannot quit', async () => {
  const { coordinator, ports, windows } = fixture();
  expect((await coordinator.request(request('commit'))).result).toBe('changed');
  await coordinator.request(request('inspect'));
  expect((await coordinator.request(request('intent', second))).result).toBe('busy');
  await coordinator.request(request('intent'));
  windows[0]!.key = 'reloaded';
  expect((await coordinator.request(request('save'))).result).toBe('changed');
  expect(ports.quit).not.toHaveBeenCalled();
  expect(ports.core).toHaveBeenLastCalledWith(first, 'abort');
});

test('an expired installer and a late window vote cannot leave submissions locked or quit', async () => {
  vi.useFakeTimers();
  const { coordinator, ports, windows } = fixture();
  const allow = Promise.withResolvers<boolean>();
  vi.mocked(windows[0]!.approve).mockReturnValueOnce(allow.promise);
  await coordinator.request(request('inspect'));
  const intent = coordinator.request(request('intent'));
  await vi.advanceTimersByTimeAsync(121_000);
  expect(ports.core).toHaveBeenLastCalledWith(first, 'abort');
  expect(coordinator.preparing).toBe(false);
  allow.resolve(true);
  expect((await intent).result).toBe('cancelled');
  expect(ports.quit).not.toHaveBeenCalled();
});

test('an active writer or a missing save receipt never authorises closing', async () => {
  const { coordinator, ports } = fixture();
  await coordinator.request(request('inspect'));
  await coordinator.request(request('intent'));
  vi.mocked(ports.core).mockResolvedValueOnce({ result: 'busy', work: 1, waiting: 0 });
  expect((await coordinator.request(request('save'))).result).toBe('busy');
  expect(ports.browser).not.toHaveBeenCalled();
  await coordinator.request(request('inspect', second));
  await coordinator.request(request('intent', second));
  vi.mocked(ports.flush).mockRejectedValueOnce(new Error('disk full'));
  expect((await coordinator.request(request('save', second))).result).toBe('window');
  expect(ports.finish).not.toHaveBeenCalled();
  expect(ports.quit).not.toHaveBeenCalled();
});

test('installer frames carry no path, script, command or unbounded version', () => {
  const valid = request('inspect');
  expect(parseRequest(valid)).toEqual(valid);
  for (const value of [
    null,
    {},
    { ...valid, id: 'old' },
    { ...valid, phase: 'launch' },
    { ...valid, action: 'uninstall' },
    { ...valid, command: 'reboot' },
    { ...valid, version: '0.4.3/../other' },
  ])
    expect(parseRequest(value)).toBeUndefined();
});
