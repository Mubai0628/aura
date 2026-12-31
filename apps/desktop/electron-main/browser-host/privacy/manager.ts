import { randomUUID } from 'node:crypto';
import type { Session, WebContents } from 'electron';
import {
  webOrigin,
  type PrivacyResult,
  type PrivacyCommand,
  type BrowserTarget,
} from '../../../shared/browser-privacy.js';
import type { BrowserPages } from '../pages.js';
import { navigationVerdict } from '../policy.js';
import { masked, AccountBook } from './accounts.js';
import { documentProtected, LoginForms } from './forms.js';
import { CleanupInterrupted, type SiteCleanup } from './cleanup.js';
import type { UserProtection } from '../local-record.js';

type Binding = BrowserTarget & { origin: string; document: string; contents: WebContents };
type Grant = Binding & { token: string; expires: number; canFill: boolean; offer: boolean };
const stale = '这次选择已过期，请回到原页面重新选择。';

export class AccountManager {
  readonly #forms: LoginForms;
  readonly #sites: SiteCleanup;
  readonly #pages: BrowserPages;
  readonly #profile: Session;
  readonly #book: AccountBook;
  #active: number | undefined;
  #grant: Grant | undefined;
  constructor(
    forms: LoginForms,
    sites: SiteCleanup,
    pages: BrowserPages,
    profile: Session,
    root: string,
    seal: UserProtection,
  ) {
    this.#forms = forms;
    this.#sites = sites;
    this.#pages = pages;
    this.#profile = profile;
    this.#book = new AccountBook(root, seal);
    pages.onShown((session, page) => {
      const current = pages.contents(session, page)?.id;
      if (this.#active !== current) {
        if (this.#grant) this.#forms.revoke(this.#grant.contents);
        this.#grant = undefined;
        this.#active = current;
        pages.credentialsChanged(session, page);
      }
    });
    pages.onState((state) => {
      const grant = this.#grant;
      if (
        grant &&
        grant.sessionId === state.sessionId &&
        grant.pageId === state.pageId &&
        !this.#valid(grant)
      )
        this.#grant = undefined;
    });
  }
  flush() {
    return this.#book.settled();
  }
  revoke(contents: WebContents) {
    this.#forms.revoke(contents);
    if (this.#grant?.contents === contents) this.#grant = undefined;
  }
  #valid(binding: Binding) {
    const { sessionId, pageId, document, origin, contents } = binding;
    const state = this.#pages.state(sessionId, pageId);
    return (
      !!state &&
      !state.closed &&
      !state.agentActive &&
      !state.loading &&
      !contents.isDestroyed() &&
      contents.id === this.#active &&
      contents === this.#pages.contents(sessionId, pageId) &&
      this.#pages.documentId(sessionId, pageId) === document &&
      webOrigin(contents.getURL()) === origin &&
      (!this.#pages.driven(sessionId, pageId) || state.userInControl || !!state.assist) &&
      navigationVerdict(
        this.#pages.policy,
        { kind: 'user', readOnly: false, approvedHosts: [] },
        contents.getURL(),
      ).allow &&
      !this.#sites.active
    );
  }
  async #inspect({ sessionId, pageId }: BrowserTarget): Promise<PrivacyResult> {
    const contents = this.#pages.contents(sessionId, pageId) as WebContents | undefined;
    const document = this.#pages.documentId(sessionId, pageId);
    const origin = contents && !contents.isDestroyed() ? webOrigin(contents.getURL()) : undefined;
    const empty = { ok: true as const, accounts: [], blocked: [], origins: [] };
    if (!origin || !origin.startsWith('https://') || !document || !contents) return empty;
    const binding = { sessionId, pageId, contents, document, origin };
    if (!this.#valid(binding)) return empty;
    const candidate = this.#forms.candidate(contents, document);
    const [book, match] = await Promise.all([
      this.#book.list(),
      candidate ? this.#book.match(candidate) : 'ignore',
    ]);
    if (!this.#valid(binding)) return empty;
    const choices = book.accounts.filter((a) => a.origin === origin);
    const token = randomUUID();
    const canFill = choices.length > 0 && (await this.#forms.send(contents, origin, token));
    if (!this.#valid(binding)) return empty;
    const suggestion =
      candidate && match !== 'ignore'
        ? { label: masked(candidate.username), update: match === 'update' }
        : undefined;
    if (!suggestion && !canFill) return empty;
    this.#grant = { ...binding, token, canFill, offer: !!suggestion, expires: Date.now() + 60_000 };
    return {
      ok: true,
      origins: [origin],
      blocked: [],
      accounts: canFill ? choices : [],
      authorization: token,
      ...(suggestion ? { suggestion } : {}),
    };
  }
  async run(command: PrivacyCommand): Promise<PrivacyResult> {
    const success = { ok: true, changed: true } as const;
    try {
      switch (command.kind) {
        case 'list': {
          const origins = await this.#sites.known();
          const book = await this.#book
            .list()
            .catch(() => ({ accounts: [], blocked: [], unavailable: true }));
          return { ok: true, origins, ...book };
        }
        case 'inspect':
          return await this.#inspect(command);
        case 'preview':
          return { ok: true, preview: await this.#sites.preview(command.origin) };
        case 'clear':
          await this.#sites.apply(command.id);
          return success;
        case 'unblock':
          await this.#book.block(command.origin, false);
          return success;
        case 'delete':
          this.#grant = undefined;
          await this.#book.delete(command.id);
          return success;
      }
      const grant = this.#grant;
      if (
        !grant ||
        grant.token !== command.authorization ||
        grant.pageId !== command.pageId ||
        grant.sessionId !== command.sessionId
      )
        return { ok: false, message: stale };
      this.#grant = undefined;
      const current = () => Date.now() < grant.expires && this.#valid(grant);
      if (!current()) return { ok: false, message: stale };
      const { contents, document, origin, token } = grant;
      if (command.kind === 'fill') {
        if (!grant.canFill) return { ok: false, message: stale };
        const login = await this.#book.get(origin, command.id);
        if (!current() || !(await this.#forms.send(contents, origin, token, login)))
          return { ok: false, message: stale };
      } else {
        const candidate = this.#forms.candidate(contents, document);
        if (!grant.offer || !candidate) return { ok: false, message: stale };
        const present = () => current() && this.#forms.candidate(contents, document) === candidate;
        if (command.kind === 'never') await this.#book.block(origin, true, present);
        if (command.kind === 'save') await this.#book.save(candidate, present);
        this.#forms.revoke(contents);
      }
      this.#pages.credentialsChanged(command.sessionId, command.pageId);
      return success;
    } catch (error) {
      const code = error instanceof Error ? error.message : '';
      let message =
        command.kind === 'preview' || command.kind === 'clear'
          ? '无法核对站点范围，请刷新后重试。'
          : '无法访问受保护的账号，请手动登录。原有账号未重置。';
      if (code === 'browser.preview_stale') message = '页面或清理范围已变化，请重新查看清除范围。';
      if (error instanceof CleanupInterrupted) message = error.message;
      if (code === 'browser.account_expired' || code === 'browser.change_expired') message = stale;
      return { ok: false, message };
    }
  }
  async protected(contents: WebContents) {
    if (contents.isDestroyed() || this.#sites.active || this.#forms.sensitive(contents))
      return true;
    if (!webOrigin(contents.getURL())) return false;
    return documentProtected(contents);
  }
  async debugBlocked(contents: WebContents, checked = false) {
    if (!checked && (await this.protected(contents))) return true;
    const url = contents.getURL();
    if (!webOrigin(url)) return false;
    if (this.#forms.privateHost(new URL(url).hostname)) return true;
    // A cookie need not be HTTP-only to be sensitive. Only a yes/no result is used.
    return this.#profile.cookies.get({ url }).then(
      (list) => list.length > 0,
      () => true,
    );
  }
}
