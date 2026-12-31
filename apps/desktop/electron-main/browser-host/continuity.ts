import { app, ipcMain, safeStorage, type Session, type WebContents } from 'electron';
import { join } from 'node:path';
import type { BrowserPageState } from '../../shared/browser-api.js';
import { BROWSER_PRIVACY_CHANNEL } from '../../shared/browser-privacy.js';
import type { BrowserHostOptions } from './index.js';
import type { BrowserPages, PageContents } from './pages.js';
import { LoginForms } from './privacy/forms.js';
import { AccountManager } from './privacy/manager.js';
import { SiteCleanup } from './privacy/cleanup.js';
import { parsePrivacy } from './privacy/command.js';
import { bindBrowserStorage } from './local-record.js';
import { TabRecords } from './recovery/records.js';
import { TabKeeper } from './recovery/tabs.js';

async function beforeReplacement(contents: WebContents, signal: AbortSignal) {
  signal.throwIfAborted();
  if (contents.isDestroyed()) return;
  if (contents.isLoading()) throw Error('browser.page_busy');
  // Preparation may still be cancelled by a second Aura window. Leave the page attached.
  const mayLeave: unknown = await contents.executeJavaScriptInIsolatedWorld(1008, [
    {
      code: `(()=>{
      if (document.querySelector('form input:is([type=password],[autocomplete=one-time-code]):focus')) return false;
      return window.dispatchEvent(new Event('beforeunload',{cancelable:true}));
    })()`,
    },
  ]);
  signal.throwIfAborted();
  if (mayLeave !== true) throw Error('browser.page_veto');
}

export class BrowserContinuity {
  readonly tabs: TabKeeper;
  readonly forms: LoginForms;
  readonly accounts: AccountManager;
  readonly sites: SiteCleanup;
  readonly #pages: BrowserPages;
  readonly #profile: Session;
  constructor(options: BrowserHostOptions, pages: BrowserPages, profile: Session) {
    this.#pages = pages;
    this.#profile = profile;
    const storage = join(app.getPath('userData'), 'browser-state');
    const protection = options.storageOwner
      ? bindBrowserStorage(safeStorage, options.storageOwner)
      : safeStorage;
    this.tabs = new TabKeeper(
      pages,
      new TabRecords(join(storage, 'sessions'), protection),
      options.core,
      ipcMain,
    );
    this.forms = new LoginForms(pages, ipcMain, profile);
    this.sites = new SiteCleanup(profile, pages, this.tabs, storage, protection);
    this.accounts = new AccountManager(this.forms, this.sites, pages, profile, storage, protection);
    ipcMain.handle(BROWSER_PRIVACY_CHANNEL, async (event, value: unknown) => {
      options.assertTrustedSender(event);
      if (pages.heldForInstaller) return { ok: false, message: '正在保存浏览器状态。请稍后再试。' };
      const command = parsePrivacy(value);
      if (!command) return { ok: false, message: '无法识别浏览器操作。' };
      if (
        command.kind !== 'list' &&
        command.kind !== 'inspect' &&
        command.kind !== 'preview' &&
        !options.window()?.isFocused()
      )
        return { ok: false, message: '请回到当前 Aura 窗口后再操作。' };
      return this.accounts.run(command);
    });
  }
  created(state: BrowserPageState, contents: PageContents) {
    this.tabs.attach(state, contents);
    this.forms.attach(contents as unknown as WebContents, {
      sessionId: state.sessionId,
      pageId: state.pageId,
    });
  }
  gone(_state: BrowserPageState, contents: PageContents) {
    this.accounts.revoke(contents as unknown as WebContents);
  }
  async close(signal?: AbortSignal) {
    if (signal) {
      if (this.sites.active) throw Error('browser.cleanup_busy');
      this.#pages.holdForInstaller(signal);
      for (const { sessionId, pageId, assist, agentActive } of this.#pages.states()) {
        const contents = this.#pages.contents(sessionId, pageId);
        if (assist || agentActive) throw Error('browser.page_busy');
        if (contents) {
          const doc = this.#pages.documentId(sessionId, pageId);
          await beforeReplacement(contents as unknown as WebContents, signal);
          if (doc !== this.#pages.documentId(sessionId, pageId))
            throw Error('browser.page_changed');
        }
      }
    }
    await Promise.all([this.tabs.flush(), this.accounts.flush(), this.sites.flush()]);
    if (!signal) {
      this.#profile.flushStorageData();
      await this.#profile.cookies.flushStore();
    }
  }
}
