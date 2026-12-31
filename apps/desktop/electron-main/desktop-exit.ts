import {
  app,
  screen,
  type BrowserWindow,
  type IpcMainInvokeEvent,
  type WebContents,
} from 'electron';
import type { CoreSupervisor } from './core-supervisor.js';
import { prepareExitThenStop } from './core-exit.js';
import { installMainDiagnostics } from './main-diagnostics.js';
import { installExitHost } from './installer/host.js';
import type { ReleaseContext } from './release.js';
import type { SubmissionJournal } from './submission-journal.js';
import { restoreWindowState, WindowStateStore } from './window-state.js';

interface DesktopExitOptions {
  dataRoot: string;
  window(): BrowserWindow | undefined;
  contents(): WebContents | undefined;
  trust(event: IpcMainInvokeEvent): void;
  detachCore(): CoreSupervisor | undefined;
  browser(signal?: AbortSignal): Promise<void>;
  submissions: SubmissionJournal;
  instances: Map<number, string>;
  flushExtra?: () => Promise<unknown>;
}

const APP_RESTART_EXIT_CODE = 75;

/** Keep ordinary desktop close separate from a reversible installer preparation. */
export function installDesktopExit(options: DesktopExitOptions) {
  let store: WindowStateStore | undefined;
  let exitCode: number | undefined;
  let coreExit: Promise<void> | undefined;
  let browserFlush: Promise<void> | undefined;
  const canQuit = () => !options.submissions.installerPending;
  const capture = (window: BrowserWindow | undefined) => {
    if (!window || window.isDestroyed()) return;
    store?.capture(window, screen.getDisplayMatching(window.getBounds()));
  };

  const diagnostics = installMainDiagnostics({
    canQuit,
    dataRoot: options.dataRoot,
    contents: options.contents,
    trust: options.trust,
    flush: () => {
      capture(options.window());
      return Promise.all([store?.close(), options.flushExtra?.(), browserFlush, coreExit]);
    },
    exitCode: () => exitCode,
    stop: () => {
      browserFlush = options.browser().catch(() => log('browser.flush_failed', {}));
      coreExit = browserFlush.then(() => prepareExitThenStop(options.detachCore()));
    },
  });
  const log = (event: string, fields: Record<string, unknown>) =>
    void diagnostics.append(event, fields);
  return {
    diagnostics,
    initialize() {
      store = new WindowStateStore(options.dataRoot, log);
    },
    restart() {
      if (!canQuit()) return false;
      exitCode = APP_RESTART_EXIT_CODE;
      app.quit();
      return true;
    },
    async restore() {
      return restoreWindowState(
        await store?.read(),
        screen.getAllDisplays(),
        screen.getPrimaryDisplay(),
      );
    },
    async captureAndFlush(window: BrowserWindow) {
      capture(window);
      await store?.flush();
    },
    watch(window: BrowserWindow) {
      const changed = () => capture(window);
      window.on('move', changed);
      window.on('resize', changed);
      window.on('maximize', changed);
      window.on('unmaximize', changed);
      window.on('enter-full-screen', changed);
      window.on('leave-full-screen', changed);
      window.on('close', (event) => {
        if (!canQuit()) event.preventDefault();
        else changed();
      });
    },
    startInstaller(release: ReleaseContext, supervisor: CoreSupervisor) {
      void installExitHost({
        release,
        supervisor,
        log,
        dataRoot: options.dataRoot,
        submissions: options.submissions,
        instances: options.instances,
        browser: options.browser,
        flush: async () => {
          const window = options.window();
          if (!store || !window || window.isDestroyed()) throw new Error('窗口已关闭');
          capture(window);
          await Promise.all([store.flushForInstaller(), options.flushExtra?.()]);
        },
      }).catch(() => log('installer.exit_unavailable', {}));
    },
  };
}
