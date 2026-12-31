// @vitest-environment node
import { spawn, type ChildProcess, type SpawnOptions } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { app, session } from 'electron';
import { afterEach, expect, test, vi } from 'vitest';
import { waitForChildExit } from '../child-exit.js';
import { SubmissionJournal } from '../submission-journal.js';
import { installedWindows } from './windows.js';
import { installExitHost, type InstallerHost } from './host.js';

vi.mock('electron', async () => {
  const { EventEmitter } = await import('node:events');
  const bucket = () => ({
    flushStorageData: vi.fn(),
    cookies: { flushStore: vi.fn().mockResolvedValue(undefined) },
  });
  const profile = bucket();
  return {
    app: Object.assign(new EventEmitter(), { quit: vi.fn() }),
    session: { defaultSession: bucket(), fromPartition: () => profile },
  };
});
vi.mock('./windows.js', () => ({ installedWindows: vi.fn() }));
vi.mock('node:child_process', async (importOriginal) => {
  const original = await importOriginal<typeof import('node:child_process')>();
  const { readFileSync } = await import('node:fs');
  return {
    ...original,
    // Only the executable is substituted. Both the bridge and the writer are OS child processes.
    spawn: vi.fn((path: string, args: string[], options: SpawnOptions) =>
      args[0] === '--installer-bridge'
        ? original.spawn(process.execPath, ['-e', readFileSync(path, 'utf8')], options)
        : original.spawn(path, args, options),
    ),
  };
});

const roots: string[] = [];
const children: ChildProcess[] = [];
afterEach(async () => {
  app.removeAllListeners('will-quit');
  for (const child of children.splice(0)) {
    child.stdin?.end();
    await waitForChildExit(child, 5_000);
  }
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
  vi.clearAllMocks();
});

function helper(disconnect: boolean) {
  return `
    const input = require('node:readline').createInterface({input: process.stdin});
    const phases = ['inspect', 'intent', 'save'${disconnect ? '' : ", 'commit'"}];
    let previous;
    input.on('line', line => {
      const result = JSON.parse(line);
      if (previous && (result.phase !== previous || result.result !== 'ok')) process.exit(4);
      const phase = phases.shift();
      if (!phase) process.exit(0);
      previous = phase;
      console.log(JSON.stringify({id:'c'.repeat(32),version:'0.4.3',action:'repair',phase}));
    });
  `;
}

test.each([true, false])(
  'a real installer helper disconnect before commit = %s',
  async (disconnect) => {
    const root = await mkdtemp(join(tmpdir(), 'aura-bridge-process-'));
    roots.push(root);
    const script = helper(disconnect);
    await writeFile(join(root, 'aura-setup.exe'), script);
    const writer = spawn(process.execPath, ['-e', 'process.stdin.resume()'], { windowsHide: true });
    children.push(writer);
    const resume = vi.fn();
    const approve = vi.fn().mockResolvedValue(true);
    vi.mocked(installedWindows).mockReturnValue([
      { key: 'window', approve, ask: async () => ({ result: 'ok', drafts: 1 }), resume },
    ]);
    const journal = new SubmissionJournal(root, {
      isEncryptionAvailable: () => false,
      encryptStringAsync: vi.fn(),
      decryptStringAsync: vi.fn(),
    });
    const steps: string[] = [];
    const flush = vi.fn().mockResolvedValue(undefined);
    const browser = vi.fn().mockResolvedValue(undefined);
    const finish = vi.fn(async () => {
      writer.stdin.end();
      await waitForChildExit(writer, 5_000);
      expect(writer.exitCode).toBe(0);
      expect(writer.killed).toBe(false);
    });
    const options: InstallerHost = {
      release: {
        versionDirectory: root,
        manifest: {
          bundle_namespace: 'aura.desktop.test.exit-bridge',
          components: [
            {
              kind: 'setup',
              relative_path: 'aura-setup.exe',
              content_hash: {
                algorithm: 'sha256',
                hex: createHash('sha256').update(script).digest('hex'),
              },
            },
          ],
        },
      } as unknown as InstallerHost['release'],
      supervisor: {
        snapshot: { payload: { state: 'ready' } },
        async requestWithBudget(_method: string, { step }: { step: string }) {
          steps.push(step);
          return { result: 'ok', work: '0', waiting: '1' };
        },
        finishInstallerExit: finish,
      } as unknown as InstallerHost['supervisor'],
      dataRoot: root,
      instances: new Map(),
      submissions: journal,
      log: vi.fn(),
      flush,
      browser,
    };
    await installExitHost(options);
    const child = vi.mocked(spawn).mock.results.at(-1)!.value as ChildProcess;
    children.push(child);
    await waitForChildExit(child, 5_000);
    expect(child.exitCode).toBe(0);
    expect(approve).toHaveBeenCalledOnce();
    expect(flush).toHaveBeenCalledOnce();
    expect(browser).toHaveBeenCalledOnce();
    expect(session.defaultSession.cookies.flushStore).toHaveBeenCalledOnce();
    expect(session.fromPartition('persist:aura-browser').cookies.flushStore).toHaveBeenCalledOnce();
    await vi.waitFor(() => expect(journal.installerPending).toBe(false));
    expect(steps).toEqual(['inspect', 'begin', 'seal', disconnect ? 'abort' : 'commit']);
    expect(finish).toHaveBeenCalledTimes(disconnect ? 0 : 1);
    expect(resume).toHaveBeenCalledTimes(disconnect ? 1 : 0);
    expect(app.quit).toHaveBeenCalledTimes(disconnect ? 0 : 1);
    if (disconnect) expect(writer.exitCode).toBeNull();
  },
);
