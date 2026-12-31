import { app, session } from 'electron';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { BROWSER_PARTITION } from '../browser-host/profile.js';
import type { CoreSupervisor } from '../core-supervisor.js';
import type { ReleaseContext } from '../release.js';
import type { SubmissionJournal } from '../submission-journal.js';
import {
  ExitCoordinator,
  parseRequest,
  refused,
  type CoreStep,
  type Report,
} from './coordination.js';
import { installedWindows } from './windows.js';

export interface InstallerHost {
  release: ReleaseContext;
  dataRoot: string;
  instances: Map<number, string>;
  supervisor: CoreSupervisor;
  submissions: SubmissionJournal;
  flush(): Promise<void>;
  browser(signal: AbortSignal): Promise<void>;
  log(event: string, fields: Record<string, unknown>): void;
}

async function askCore(core: CoreSupervisor, id: string, step: CoreStep): Promise<Report> {
  if (core.snapshot.payload.state !== 'ready') return refused('core');
  const answer = await core.requestWithBudget('runtime.installer_exit', { id, step }, 12_000);
  if (!answer || typeof answer !== 'object') return refused('core');
  const { result, work, waiting } = answer as Record<string, unknown>;
  const count = (value: unknown) => typeof value === 'string' && /^\d{1,8}$/u.test(value);
  if (
    !count(work) ||
    !count(waiting) ||
    (result !== 'busy' && result !== 'ok' && result !== 'process')
  )
    return refused('core');
  return { ...refused(result), work: Number(work), waiting: Number(waiting) };
}

/** The authenticated bridge supplies the request and owns the final exit receipt.
 * No file names or renderer-controlled channels enter the desktop coordination steps. */
export function desktopCoordinator(
  host: Omit<InstallerHost, 'release' | 'dataRoot'>,
  confirmed: (id: string) => void,
) {
  let owner: string | undefined;
  return new ExitCoordinator({
    windows: () => installedWindows(host.instances),
    core: async (id, step) => {
      if (step === 'begin') {
        if (!host.submissions.pauseForInstaller(id)) return refused('busy');
        owner = id;
      }
      try {
        return await askCore(host.supervisor, id, step);
      } finally {
        if (step === 'abort') host.submissions.resumeAfterInstaller(id);
      }
    },
    browser: async (signal) => {
      await host.browser(signal);
      const profile = session.fromPartition(BROWSER_PARTITION);
      profile.flushStorageData();
      await profile.cookies.flushStore();
    },
    flush: async () => {
      await host.flush();
      session.defaultSession.flushStorageData();
      await session.defaultSession.cookies.flushStore();
    },
    finish: () => host.supervisor.finishInstallerExit(),
    quit: () => {
      if (owner) confirmed(owner);
    },
    log: (phase, result) => host.log('installer.exit', { phase, result }),
  });
}

/** Start only this version's checked setup component. The pipe ACL and both process identities
 * are checked there. No renderer can open the installer endpoint through a preload call. */
export async function installExitHost(host: InstallerHost): Promise<void> {
  const component = host.release.manifest.components.find((item) => item.kind === 'setup');
  if (
    component?.relative_path !== 'aura-setup.exe' ||
    component.content_hash.algorithm !== 'sha256'
  )
    return;
  const file = join(host.release.versionDirectory, component.relative_path);
  if (
    createHash('sha256')
      .update(await readFile(file))
      .digest('hex') !== component.content_hash.hex
  )
    throw new Error('installer component changed');
  const helper = spawn(file, ['--installer-bridge'], {
    cwd: host.release.versionDirectory,
    windowsHide: true,
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  let quitting = false;
  let owner: string | undefined;
  const exit = desktopCoordinator(host, (id) => {
    quitting = true;
    owner = id;
    // The bridge closes only after writing the commit receipt.
    if (helper.exitCode !== null || helper.signalCode !== null) close();
    else setTimeout(close, 4_000).unref();
  });

  const close = () => {
    void exit.cancel();
    if (quitting) {
      quitting = false;
      helper.stdin.end();
      if (owner) host.submissions.resumeAfterInstaller(owner);
      app.quit();
    }
  };
  helper.on('error', close);
  helper.stdin.on('error', close);
  helper.once('exit', close);
  app.once('will-quit', () => helper.stdin.end());
  helper.stdin.write(
    JSON.stringify({
      parent: process.pid,
      data_root: host.dataRoot,
      namespace: host.release.manifest.bundle_namespace,
    }) + '\n',
  );

  const lines = createInterface({ input: helper.stdout, crlfDelay: Infinity });
  lines.on('line', (line) => {
    let raw: unknown;
    try {
      raw = JSON.parse(line) as unknown;
    } catch {
      raw = undefined;
    }
    const request = parseRequest(raw);
    if (!request) {
      helper.stdin.end();
      void exit.cancel();
      return;
    }
    void exit.request(request).then(
      (report) => {
        if (request.phase !== 'abort' && helper.stdin.writable)
          helper.stdin.write(
            JSON.stringify({ id: request.id, phase: request.phase, ...report }) + '\n',
          );
      },
      () => {
        helper.stdin.end();
        void exit.cancel();
      },
    );
  });
}
