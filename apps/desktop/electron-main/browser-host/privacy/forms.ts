import { randomUUID } from 'node:crypto';
import type { IpcMain, IpcMainEvent, Session, WebContents } from 'electron';
import { webOrigin, type BrowserTarget } from '../../../shared/browser-privacy.js';
import type { BrowserPages } from '../pages.js';
import { validLogin, type Login } from './accounts.js';

const channel = 'aura:private:v1:browser-login';
const message = 'aura:private:v1:browser-form';
const ttl = 60_000;
const secretSelector =
  'input[type="password" i],input[autocomplete*="one-time-code" i],input[autocomplete*="cc-" i],iframe[title*="captcha" i]';
export const documentProtected = async (contents: WebContents) => {
  try {
    if (contents.isDestroyed()) return true;
    // The page world cannot change the probe or return form values.
    return (
      (await contents.executeJavaScriptInIsolatedWorld(1008, [
        { code: 'Boolean(document.querySelector(' + JSON.stringify(secretSelector) + '))' },
      ])) !== false
    );
  } catch {
    return true;
  }
};

interface Candidate {
  login: Login;
  action: string;
  expires: number;
  sent: boolean;
  authenticated: boolean;
  document?: string;
}
type AwaitedForm = { sender: WebContents; reply: (ok: boolean) => void };

export class LoginForms {
  readonly #pages: BrowserPages;
  readonly #pending = new Map<string, AwaitedForm>();
  readonly #candidates = new Map<WebContents, Candidate>();
  readonly #protected = new WeakSet<WebContents>();
  readonly #userTouched = new WeakSet<WebContents>();
  readonly #sessions = new Set<string>();
  constructor(pages: BrowserPages, ipc: IpcMain, profile: Session) {
    this.#pages = pages;
    ipc.on(channel, (event, raw: unknown) => this.#receive(event, raw));
    // The metadata-only signal is evidence in addition to a successful same-origin page
    // replacing a submitted form. Values never leave Chromium's cookie manager.
    profile.cookies.on('changed', (_event, cookie, _cause, removed) => {
      const domain = cookie.domain?.replace(/^\./u, '').toLowerCase();
      if (removed || !cookie.secure || !cookie.httpOnly || !domain) return;
      this.#sessions.add(domain);
      for (const item of this.#candidates.values()) {
        const host = new URL(item.login.origin).hostname;
        if (item.sent && (host === domain || (!cookie.hostOnly && host.endsWith('.' + domain))))
          item.authenticated = true;
      }
    });
  }
  #human(target: BrowserTarget) {
    const { sessionId, pageId } = target;
    const current = this.#pages.state(sessionId, pageId);
    return (
      current &&
      !current.closed &&
      (!this.#pages.driven(sessionId, pageId) || !!current.assist || current.userInControl)
    );
  }
  #receive(event: IpcMainEvent, raw: unknown) {
    const sender = event.sender;
    if (sender.isDestroyed() || !event.senderFrame || sender.mainFrame !== event.senderFrame)
      return;
    const target = this.#pages.owner(sender.id);
    if (!target || !raw || typeof raw !== 'object') return;
    const origin = webOrigin(event.senderFrame.url);
    if (!origin?.startsWith('https://') || origin !== webOrigin(sender.getURL())) return;
    const { kind, id, ok, username, password, action, blocked } = raw as Record<string, unknown>;
    if (kind === 'response' && typeof id === 'string') {
      const expected = this.#pending.get(id);
      if (expected?.sender === sender) expected.reply(ok === true);
      return;
    }
    if (kind === 'protected') {
      if (blocked === true) {
        this.#protected.add(sender);
        if (this.#pages.driven(target.sessionId, target.pageId))
          this.#pages.setUserControl(target.sessionId, target.pageId, true);
      } else if (blocked === false) this.#protected.delete(sender);
      this.#pages.credentialsChanged(target.sessionId, target.pageId);
      return;
    }
    if (
      kind !== 'login' ||
      typeof username !== 'string' ||
      typeof password !== 'string' ||
      typeof action !== 'string' ||
      webOrigin(action) !== origin ||
      !this.#human(target) ||
      !this.#pages.visible(target.sessionId, target.pageId) ||
      !this.#userTouched.has(sender) ||
      !this.#pages.policy.enabled
    )
      return;
    const login = { origin, username, password };
    if (!validLogin(login)) return;
    this.#userTouched.delete(sender);
    const candidate: Candidate = {
      login,
      action,
      expires: Date.now() + ttl,
      sent: false,
      authenticated: false,
    };
    this.#candidates.set(sender, candidate);
    const expires = candidate.expires;
    setTimeout(() => {
      if (this.#candidates.get(sender)?.expires === expires) {
        this.#candidates.delete(sender);
        this.#pages.credentialsChanged(target.sessionId, target.pageId);
      }
    }, ttl).unref();
  }
  attach(contents: WebContents, target: BrowserTarget) {
    contents.on('input-event', (_event, event) => {
      if (!this.#human(target) || !this.#pages.visible(target.sessionId, target.pageId)) return;
      if (['keyDown', 'mouseDown', 'touchStart', 'rawKeyDown'].includes(event.type))
        this.#userTouched.add(contents);
    });
    contents.on('did-start-navigation', (details) => {
      if (!details.isMainFrame) return;
      this.#userTouched.delete(contents);
      const candidate = this.#candidates.get(contents);
      if (candidate && (candidate.document || webOrigin(details.url) !== candidate.login.origin))
        this.#candidates.delete(contents);
    });
    contents.on('did-navigate', (_event, url, status) => {
      this.#protected.delete(contents);
      const item = this.#candidates.get(contents);
      if (!item) return;
      if (
        !item.sent ||
        status < 200 ||
        status >= 300 ||
        webOrigin(url) !== item.login.origin ||
        !this.#human(target) ||
        item.expires < Date.now()
      ) {
        this.#candidates.delete(contents);
        return;
      }
      item.document = this.#pages.documentId(target.sessionId, target.pageId)!;
    });
    contents.on('did-fail-load', (_event, code, _reason, _url, top) => {
      if (top && code !== -3) this.#candidates.delete(contents);
    });
    contents.on('did-finish-load', () => {
      const item = this.#candidates.get(contents);
      if (!item?.document) return;
      void documentProtected(contents).then((blocked) => {
        if (this.#candidates.get(contents) !== item) return;
        if (
          blocked ||
          !item.authenticated ||
          item.document !== this.#pages.documentId(target.sessionId, target.pageId)
        )
          this.#candidates.delete(contents);
        this.#pages.credentialsChanged(target.sessionId, target.pageId);
      });
    });
    contents.once('destroyed', () => this.revoke(contents));
  }
  request(webContentsId: number, url: string, method: string | undefined) {
    for (const [sender, item] of this.#candidates) {
      if (!sender.isDestroyed() && sender.id === webContentsId) {
        if (!item.sent && item.action === url && method === 'POST') item.sent = true;
        else if (!item.sent || webOrigin(url) !== item.login.origin)
          this.#candidates.delete(sender);
      }
    }
  }
  candidate(contents: WebContents, doc: string): Login | undefined {
    const item = this.#candidates.get(contents);
    return item && item.authenticated && item.document === doc && item.expires > Date.now()
      ? item.login
      : undefined;
  }
  revoke(contents: WebContents) {
    this.#candidates.delete(contents);
    this.#userTouched.delete(contents);
    for (const request of this.#pending.values())
      if (request.sender === contents) request.reply(false);
  }
  sensitive(contents: WebContents) {
    return this.#protected.has(contents) || this.#candidates.has(contents);
  }
  privateHost(host: string) {
    for (const domain of this.#sessions)
      if (host === domain || host.endsWith('.' + domain)) return true;
    return false;
  }
  send(contents: WebContents, origin: string, grant: string, login?: Login): Promise<boolean> {
    if (
      contents.isDestroyed() ||
      webOrigin(contents.getURL()) !== origin ||
      !origin.startsWith('https://')
    )
      return Promise.resolve(false);
    const id = randomUUID();
    return new Promise((resolve) => {
      const timer = setTimeout(() => reply(false), 1400);
      const reply = (ok: boolean) => {
        clearTimeout(timer);
        this.#pending.delete(id);
        resolve(ok);
      };
      this.#pending.set(id, { sender: contents, reply });
      try {
        contents.mainFrame.send(
          message,
          login
            ? {
                kind: 'fill',
                id,
                origin,
                grant,
                username: login.username,
                password: login.password,
              }
            : { kind: 'probe', id, origin, grant },
        );
      } catch {
        reply(false);
      }
    });
  }
}
