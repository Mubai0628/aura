// @vitest-environment node
import { mkdir, mkdtemp, readFile, readdir, rm, stat, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { IpcMainInvokeEvent } from 'electron';
import type { UiSettingsSnapshot } from '@aura/contracts/generated';
import { afterEach, expect, test, vi } from 'vitest';
import { agentRouteHandler } from './command-directory.js';
import type { CoreSupervisor } from './core-supervisor.js';
import { startUiGpuPreference } from './ui-gpu-preference.js';

vi.mock('electron', () => ({ app: {}, dialog: {}, shell: {} }));

const roots: string[] = [];
afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
});

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'aura-ui-gpu-test-'));
  roots.push(root);
  const file = join(root, 'ui-gpu-preference.v1.json');
  const calls: string[] = [];
  const app = {
    commandLine: { appendSwitch: (name: string) => calls.push(name) },
    whenReady: async () => {
      calls.push('ready');
    },
  };
  const log = vi.fn(async () => undefined);
  return { root, file, calls, log, start: () => startUiGpuPreference(app, root, log) };
}

function snapshot(revision: number, value?: boolean): UiSettingsSnapshot {
  return {
    revision,
    issue: null,
    settings: {
      show_debug_information: false,
      default_terminal: 'power_shell',
      ...(value === undefined ? {} : { high_frame_rate: value }),
    },
  };
}

test.each([
  ['missing', undefined, true],
  ['broken JSON', '{', true],
  ['old version', '{"schema_version":0,"high_frame_rate":false}', true],
  ['non-boolean', '{"schema_version":1,"high_frame_rate":"false"}', true],
  ['off', '{"schema_version":1,"high_frame_rate":false}', false],
  ['on', '{"schema_version":1,"high_frame_rate":true}', true],
])(
  'startup applies the switch before readiness when the mirror is %s',
  async (_name, body, enabled) => {
    const f = await fixture();
    if (body !== undefined) await writeFile(f.file, body);
    await f.start().ready;
    expect(f.calls).toEqual(enabled ? ['force_high_performance_gpu', 'ready'] : ['ready']);
    expect(f.log).not.toHaveBeenCalled();
  },
);

test('a missing mirror is rebuilt, unchanged choices stay on disk, and an older reply cannot revert a save', async () => {
  const f = await fixture();
  const gpu = f.start();
  await gpu.observe(snapshot(1));
  expect(JSON.parse(await readFile(f.file, 'utf8'))).toEqual({
    schema_version: 1,
    high_frame_rate: true,
  });
  await gpu.observe(snapshot(2, false));
  expect(JSON.parse(await readFile(f.file, 'utf8'))).toEqual({
    schema_version: 1,
    high_frame_rate: false,
  });
  await utimes(f.file, 100000, 100000);
  const before = (await stat(f.file)).mtimeMs;
  await gpu.observe(snapshot(3, false));
  await gpu.observe(snapshot(1, true));
  expect((await stat(f.file)).mtimeMs).toBe(before);
  await gpu.observe(snapshot(4));
  expect(JSON.parse(await readFile(f.file, 'utf8'))).toEqual({
    schema_version: 1,
    high_frame_rate: true,
  });
  expect(await readdir(f.root)).toEqual(['ui-gpu-preference.v1.json']);
});

test('reading an unavailable mirror allows startup and failed replacements are diagnostic only', async () => {
  const f = await fixture();
  await mkdir(f.file);
  const gpu = f.start();
  await gpu.ready;
  expect(f.calls).toEqual(['force_high_performance_gpu', 'ready']);
  expect(f.log).not.toHaveBeenCalled();
  await expect(gpu.observe(snapshot(1, false))).resolves.toBeUndefined();
  expect(f.log).toHaveBeenCalledOnce();
  expect(await readdir(f.root)).toEqual(['ui-gpu-preference.v1.json']);
});

test('the actual Main route handler records only successful UI settings replies', async () => {
  const f = await fixture();
  const gpu = f.start();
  const read = snapshot(1);
  const updated = snapshot(2, false);
  const requestAgent = vi
    .fn()
    .mockResolvedValueOnce(read)
    .mockResolvedValueOnce(updated)
    .mockRejectedValueOnce(new Error('fixture conflict'));
  const handle = agentRouteHandler(
    { requestAgent } as unknown as CoreSupervisor,
    () => {
      throw new Error('A settings request does not need a window');
    },
    undefined,
    undefined,
    undefined,
    gpu.observe,
  );
  const event = {} as IpcMainInvokeEvent;
  expect(await handle(event, 'ui.settings.get', {})).toBe(read);
  expect(JSON.parse(await readFile(f.file, 'utf8'))).toMatchObject({ high_frame_rate: true });
  const params = { expected_revision: 1, settings: updated.settings };
  expect(await handle(event, 'ui.settings.update', params)).toBe(updated);
  await expect(handle(event, 'ui.settings.update', params)).rejects.toThrow('fixture conflict');
  expect(JSON.parse(await readFile(f.file, 'utf8'))).toEqual({
    schema_version: 1,
    high_frame_rate: false,
  });
  expect(requestAgent.mock.calls).toEqual([
    ['ui.settings.get', {}],
    ['ui.settings.update', params],
    ['ui.settings.update', params],
  ]);
});
