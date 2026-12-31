/**
 * The pages of Aura's built-in browser. Each page is a WebContentsView kept in the Aura
 * window (shown in the right sidebar, otherwise hidden but still running); a session's model
 * page and the tabs the user opened are kept apart, until the user hands one of theirs to the
 * model, which then drives it as its own page. Every load passes the site policy.
 */
import { randomUUID } from 'node:crypto';
import type { BrowserContinuity } from './continuity.js';
import {
  MODEL_PAGE_ID,
  type BrowserAssistState,
  type BrowserBounds,
  type BrowserNoticeKind,
  type BrowserPageState,
} from '../../shared/browser-api.js';
import { addressFromInput } from './address.js';
import { wirePage } from './page-events.js';
import { DownloadObservation } from './download-observation.js';
import { ReleasedPages, type PageNavigation } from './released-pages.js';
import {
  navigationVerdict,
  refusalText,
  subrequestVerdict,
  type BrowserPolicy,
  type PageAccess,
} from './policy.js';

type Listener = (...args: never[]) => void;

/** The parts of Electron's WebContents a page uses; tests pass a fake. */
export interface PageContents {
  readonly id: number;
  loadURL(url: string): Promise<void>;
  getURL(): string;
  getTitle(): string;
  isLoading(): boolean;
  isDestroyed(): boolean;
  stop(): void;
  reload(): void;
  close(): void;
  readonly navigationHistory: {
    canGoBack(): boolean;
    canGoForward(): boolean;
    goBack(): void;
    goForward(): void;
  };
  setWindowOpenHandler(handler: (details: { url: string }) => { action: 'deny' }): void;
  on(event: string, listener: Listener): unknown;
  /** The page's DevTools, detached, for the user. */
  openDevTools(options: { mode: 'detach'; activate: boolean; title?: string }): void;
}
export interface PageView {
  readonly webContents: PageContents;
  setBounds(bounds: BrowserBounds): void;
  setVisible(visible: boolean): void;
}
export interface PageViews {
  create(): PageView;
  attach(view: PageView): void;
  detach(view: PageView): void;
}

export interface BrowserRequest {
  webContentsId?: number | undefined;
  method?: string;
  resourceType: string;
  url: string;
}

interface Page {
  readonly key: string;
  documentId: string;
  downloads: DownloadObservation;
  readonly view: PageView;
  access: PageAccess;
  state: BrowserPageState;
  lastUsed: number;
  shown: boolean;
  /** Where the sidebar last showed it (window coordinates). */
  bounds?: BrowserBounds;
  /** Set while a navigation the user typed is loading: it is judged as the user's. */
  userNavigation: boolean;
  /** Why a recent load was refused, by address, for the failure that follows. */
  readonly refusals: Map<string, string>;
  /** What the user did to the model's page since the model last looked at it. */
  userHad?: UserTouch | undefined;
  /** A page the user handed over: how the model's own navigations of it may go, from Core. */
  modelAccess?: PageAccess | undefined;
}

/**
 * How the user changed a page the model drives: took it over, navigated it from the toolbar, or
 * handed it over and so gave the model a page it has not seen.
 */
export type UserTouch = 'took_over' | 'navigated' | 'handed_over';

const USER: PageAccess = { kind: 'user', readOnly: false, approvedHosts: [] };
const pageKey = (sessionId: string, pageId: string) => `${sessionId}\u0000${pageId}`;

export class BrowserPages {
  continuity?: BrowserContinuity;

  readonly #views: PageViews;
  readonly #limit: number;
  readonly #now: () => number;
  readonly #pages = new Map<string, Page>();
  #installerHold: AbortSignal | undefined;
  readonly #released = new ReleasedPages();
  readonly #listeners = new Set<(state: BrowserPageState) => void>();
  readonly #shown = new Set<(sessionId: string, pageId: string, bounds: BrowserBounds) => void>();
  /** The last page id each conversation gave a page the user handed over; ids are not reused. */
  readonly #handedIds = new Map<string, number>();
  // Closed until the settings are read: a browser must not run on rules it has not seen.
  #policy: BrowserPolicy = { enabled: false, allowed: [], blocked: [], closedBecause: 'unread' };

  constructor(views: PageViews, options: { limit?: number; now?: () => number } = {}) {
    this.#views = views;
    this.#limit = options.limit ?? 8;
    this.#now = options.now ?? Date.now;
  }

  get policy(): BrowserPolicy {
    return this.#policy;
  }

  setPolicy(policy: BrowserPolicy): void {
    this.#policy = policy;
    if (!policy.enabled)
      for (const page of [...this.#pages.values()])
        this.#close(
          page,
          refusalText({ allow: false, reason: 'disabled', because: policy.closedBecause }),
        );
  }

  onState(listener: (state: BrowserPageState) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  states(): BrowserPageState[] {
    return [...this.#pages.values()].map((page) => ({ ...page.state }));
  }

  state(sessionId: string, pageId: string): BrowserPageState | undefined {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    return page === undefined ? this.#released.state(sessionId, pageId) : { ...page.state };
  }

  async ensureRecovered(session: string, page: string, access?: PageAccess) {
    return this.continuity?.tabs.resume(session, page, access) ?? 'live';
  }

  visible(session: string, page: string) {
    return !this.heldForInstaller && this.#pages.get(pageKey(session, page))?.shown === true;
  }

  get heldForInstaller() {
    return this.#installerHold !== undefined;
  }

  /** A WebContentsView lies outside the inert renderer DOM. Hide it without destroying
   * its page, so cancelling a sealed replacement can hand it back intact. */
  holdForInstaller(signal: AbortSignal) {
    signal.throwIfAborted();
    if (this.#installerHold === signal) return;
    if (this.#installerHold) throw Error('browser.exit_pending');
    this.#installerHold = signal;
    signal.addEventListener(
      'abort',
      () => {
        if (this.#installerHold !== signal) return;
        this.#installerHold = undefined;
        for (const item of this.#pages.values()) {
          if (item.shown && !item.view.webContents.isDestroyed()) item.view.setVisible(true);
        }
      },
      { once: true },
    );
    for (const item of this.#pages.values()) if (item.shown) item.view.setVisible(false);
  }

  markRecovered(session: string, page: string, priorHandoff: boolean, notice?: string) {
    const target = this.#pages.get(pageKey(session, page));
    if (!target) return;
    if (page === MODEL_PAGE_ID) target.userHad = 'navigated';
    this.#update(target, {
      priorHandoff,
      userInControl: priorHandoff,
      ...(notice ? { notice: { kind: 'failed', text: notice } } : {}),
    });
  }

  credentialsChanged(session: string, page: string) {
    const target = this.#pages.get(pageKey(session, page));
    if (target) this.#update(target, { loginRevision: (target.state.loginRevision ?? 0) + 1 });
  }

  restore(sessionId: string, pageId: string, access: PageAccess, url: string) {
    const page = this.#open(sessionId, pageId, access, { url, byUser: true });
    if (page) page.userNavigation = false;
    return page?.view.webContents;
  }

  /** The page, created on first use. */
  open(sessionId: string, pageId: string, access?: PageAccess, url?: string): BrowserPageState {
    const page = this.#open(
      sessionId,
      pageId,
      access,
      url === undefined ? undefined : { url, byUser: false },
    );
    return { ...(page?.state ?? this.#released.state(sessionId, pageId)!) };
  }

  show(sessionId: string, pageId: string, bounds: BrowserBounds): BrowserPageState {
    const page = this.#open(sessionId, pageId);
    if (page === undefined) return this.#released.state(sessionId, pageId)!;
    for (const other of this.#pages.values())
      if (other !== page && other.shown) {
        other.shown = false;
        other.view.setVisible(false);
      }
    page.view.setBounds(bounds);
    page.view.setVisible(!this.heldForInstaller);
    page.shown = true;
    page.bounds = bounds;
    for (const listener of this.#shown) listener(sessionId, pageId, bounds);
    return { ...page.state };
  }

  /** Told each time a page is shown, with where. */
  onShown(
    listener: (sessionId: string, pageId: string, bounds: BrowserBounds) => void,
  ): () => void {
    this.#shown.add(listener);
    return () => this.#shown.delete(listener);
  }

  /** The page's web contents, if it is open. */
  contents(sessionId: string, pageId: string): PageContents | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.view.webContents;
  }

  documentId(sessionId: string, pageId: string): string | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.documentId;
  }

  downloads(sessionId: string, pageId: string): DownloadObservation | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.downloads;
  }

  /** Where the sidebar last showed the page. */
  bounds(sessionId: string, pageId: string): BrowserBounds | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.bounds;
  }

  /**
   * A model's request for the user's help starts or ends. Meanwhile the page is the user's: its
   * navigations are judged as theirs, and their touch does not take it over from the model.
   */
  setAssist(sessionId: string, pageId: string, assist: BrowserAssistState | undefined): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined || !driven(page)) return;
    page.documentId = randomUUID();
    this.#update(page, assist === undefined ? { assist, userInControl: false } : { assist });
  }

  /** A model action is running on the page now, or has ended. */
  setAgentActive(sessionId: string, pageId: string, active: boolean): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page !== undefined && page.state.agentActive !== active)
      this.#update(page, { agentActive: active });
  }

  /** The session and page a web contents belongs to. */
  owner(webContentsId: number): { sessionId: string; pageId: string } | undefined {
    const page = this.#byContents(webContentsId);
    return page === undefined
      ? undefined
      : { sessionId: page.state.sessionId, pageId: page.state.pageId };
  }

  hide(sessionId: string, pageId: string): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined || !page.shown) return;
    page.shown = false;
    page.view.setVisible(false);
  }

  /** What the user typed in the address bar. */
  navigate(sessionId: string, pageId: string, input: string): string | undefined {
    const url = addressFromInput(input);
    if (url === undefined) return '请输入网址，例如 example.com 或 localhost:5173';
    const page = this.#open(sessionId, pageId, undefined, { url, byUser: true });
    if (page === undefined) return this.#released.state(sessionId, pageId)?.notice?.text;
    const verdict = navigationVerdict(this.#policy, USER, url);
    if (!verdict.allow) {
      this.#update(page, { notice: { kind: 'blocked', text: refusalText(verdict) } });
      return refusalText(verdict);
    }
    page.userNavigation = true;
    page.downloads.interrupt();
    if (driven(page)) page.userHad ??= 'navigated';
    this.#update(page, { notice: undefined });
    void page.view.webContents.loadURL(url).catch(() => undefined);
    return undefined;
  }

  /**
   * A workspace web page the user opened from Aura, in a page of their own. Main found the
   * file inside the workspace first; the page may then open that workspace's files, no others.
   */
  openFile(sessionId: string, pageId: string, url: string, fileRoot: string): string | undefined {
    if (pageId === MODEL_PAGE_ID) return '只能在你自己的页面中打开工作区文件';
    const page = this.#open(sessionId, pageId, { ...USER, fileRoot }, { url, byUser: true });
    if (page === undefined) return this.#released.state(sessionId, pageId)?.notice?.text;
    page.access = { ...USER, fileRoot };
    const verdict = navigationVerdict(this.#policy, page.access, url);
    if (!verdict.allow) {
      this.#update(page, { notice: { kind: 'blocked', text: refusalText(verdict) } });
      return refusalText(verdict);
    }
    page.userNavigation = true;
    this.#update(page, { notice: undefined });
    void page.view.webContents.loadURL(url).catch(() => undefined);
    return undefined;
  }

  /** A model's navigation: judged by the page's model access, never as the user's own typing. */
  loadForModel(sessionId: string, pageId: string, url: string): Promise<void> | undefined {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined) return undefined;
    page.downloads.interrupt();
    page.userNavigation = false;
    this.#update(page, { notice: undefined });
    return page.view.webContents.loadURL(url);
  }

  /** Why the last load of this address was refused, if it was. */
  refusal(sessionId: string, pageId: string, url: string): string | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.refusals.get(url);
  }

  /** Back, forward, reload or stop: the user's from the toolbar, or a model's (`byModel`). */
  history(
    sessionId: string,
    pageId: string,
    kind: 'back' | 'forward' | 'reload' | 'stop',
    byModel = false,
  ): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined) return;
    const contents = page.view.webContents;
    page.downloads.interrupt();
    page.userNavigation = !byModel && kind !== 'stop';
    if (page.userNavigation && driven(page)) page.userHad ??= 'navigated';
    if (kind === 'back' && contents.navigationHistory.canGoBack())
      contents.navigationHistory.goBack();
    else if (kind === 'forward' && contents.navigationHistory.canGoForward())
      contents.navigationHistory.goForward();
    else if (kind === 'reload') contents.reload();
    else if (kind === 'stop') contents.stop();
  }

  close(sessionId: string, pageId: string): void {
    this.#released.forget(sessionId, pageId);
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page !== undefined) this.#close(page, undefined);
  }

  /** A deleted conversation takes its pages with it. */
  closeSession(sessionId: string): void {
    this.#released.forgetSession(sessionId);
    this.#handedIds.delete(sessionId);
    for (const page of [...this.#pages.values()])
      if (page.state.sessionId === sessionId) this.#close(page, undefined);
  }

  setUserControl(sessionId: string, pageId: string, user: boolean): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (
      page === undefined ||
      (!driven(page) && !this.continuity?.tabs.needsHandoff(sessionId, pageId))
    )
      return;
    if (user || page.state.userInControl !== user) page.documentId = randomUUID();
    if (user) {
      page.userHad = 'took_over';
      page.downloads.interrupt();
    }
    this.#update(page, { userInControl: user });
  }

  /**
   * The user's open page goes to the conversation's model, which drives it as its own page from
   * now on under the id returned. The model's own page, and a page not open, are not handed.
   */
  handOver(sessionId: string, pageId: string): string | undefined {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined || pageId === MODEL_PAGE_ID) return undefined;
    if (page.state.handedAs !== undefined) return page.state.handedAs;
    const high = Math.max(
      this.#handedIds.get(sessionId) ?? 0,
      this.continuity?.tabs.highWater(sessionId) ?? 0,
    );
    const next = this.continuity?.tabs.regrant(sessionId, pageId) ?? high + 1;
    this.#handedIds.set(sessionId, Math.max(high, next));
    page.documentId = randomUUID();
    page.userHad = 'handed_over';
    this.#update(page, { handedAs: `p${next}`, priorHandoff: false });
    return `p${next}`;
  }

  /** The page the user handed over as `id`, while it is open. */
  handed(sessionId: string, id: string): string | undefined {
    for (const page of this.#pages.values())
      if (page.state.sessionId === sessionId && page.state.handedAs === id)
        return page.state.pageId;
    return undefined;
  }

  /** Whether the model drives the page: its own, or one the user handed over. */
  driven(sessionId: string, pageId: string): boolean {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    return page !== undefined && driven(page);
  }

  /**
   * What the user did to a page the model drives since
   * the model last looked at it, and so may have changed there.
   */
  userHad(sessionId: string, pageId: string = MODEL_PAGE_ID): UserTouch | undefined {
    return this.#pages.get(pageKey(sessionId, pageId))?.userHad;
  }

  /** The model has seen the page as it is now, the user no longer holding it. */
  modelLooked(sessionId: string, pageId: string = MODEL_PAGE_ID): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page !== undefined && !page.state.userInControl) page.userHad = undefined;
  }

  dismissNotice(sessionId: string, pageId: string): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page !== undefined) this.#update(page, { notice: undefined });
  }

  /**
   * A model page's access, as Core states it with each command; a page the user handed over
   * keeps its own for what the user does on it.
   */
  setAccess(sessionId: string, pageId: string, access: PageAccess): void {
    const page = this.#pages.get(pageKey(sessionId, pageId));
    if (page === undefined) return;
    if (page.state.handedAs !== undefined) page.modelAccess = access;
    else page.access = access;
  }

  notice(webContentsId: number, kind: BrowserNoticeKind, text: string, filename?: string): void {
    const page = this.#byContents(webContentsId);
    if (page !== undefined) {
      if (kind === 'download' && filename !== undefined)
        page.downloads.block(filename, this.#now());
      this.#update(page, { notice: { kind, text } });
    }
  }

  /** The session's one choke point: every request of every page passes here. */
  allowRequest(request: BrowserRequest): boolean {
    const page =
      request.webContentsId === undefined ? undefined : this.#byContents(request.webContentsId);
    if (this.continuity?.sites.paused(request.url, request.webContentsId)) return false;
    if (request.resourceType === 'mainFrame') {
      if (page === undefined || this.heldForInstaller) return false;
      const verdict = navigationVerdict(this.#policy, this.#access(page), request.url);
      if (verdict.allow) {
        this.continuity?.tabs.request(page.view.webContents, request);
        this.continuity?.forms.request(page.view.webContents.id, request.url, request.method);
        return true;
      }
      page.refusals.set(request.url, refusalText(verdict));
      return false;
    }
    const top = page?.view.webContents.getURL() ?? '';
    const root = page?.modelAccess?.fileRoot ?? page?.access.fileRoot;
    return subrequestVerdict(this.#policy, top, request.url, root).allow;
  }

  /**
   * Whose rules a navigation of the page follows now. A user's page follows its own until the
   * model moves it; what the user does on a page the model drives follows the user's.
   */
  #access(page: Page): PageAccess {
    const model = page.access.kind === 'model' ? page.access : page.modelAccess;
    if (model === undefined) return page.access;
    const users =
      page.userNavigation ||
      page.state.assist !== undefined ||
      (page.modelAccess !== undefined && page.state.userInControl);
    if (!users) return model;
    return page.access.kind === 'user' ? page.access : USER;
  }

  #byContents(id: number): Page | undefined {
    for (const page of this.#pages.values()) if (page.view.webContents.id === id) return page;
    return undefined;
  }

  #open(
    sessionId: string,
    pageId: string,
    access?: PageAccess,
    navigation?: PageNavigation,
  ): Page | undefined {
    const key = pageKey(sessionId, pageId);
    const existing = this.#pages.get(key);
    if (existing !== undefined) {
      existing.lastUsed = this.#now();
      return existing;
    }
    const restored = this.#released.restore(sessionId, pageId, this.#policy, access, navigation);
    if (restored?.state.closed) {
      for (const listener of this.#listeners) listener({ ...restored.state });
      return undefined;
    }
    this.#evict();
    const view = this.#views.create();
    const page: Page = {
      key,
      documentId: randomUUID(),
      downloads: new DownloadObservation(),
      view,
      access:
        restored?.access ??
        access ??
        (pageId === MODEL_PAGE_ID ? { kind: 'model', readOnly: true, approvedHosts: [] } : USER),
      state: restored?.state ?? {
        sessionId,
        pageId,
        url: 'about:blank',
        title: '',
        loading: false,
        canGoBack: false,
        canGoForward: false,
        agentActive: false,
        userInControl: false,
        closed: false,
      },
      lastUsed: this.#now(),
      shown: false,
      userNavigation: navigation?.byUser ?? false,
      refusals: new Map(),
    };
    this.#pages.set(key, page);
    wirePage(page, {
      policy: () => this.#policy,
      access: () => this.#access(page),
      documentChanged: () => {
        page.documentId = randomUUID();
      },
      update: (change) => this.#update(page, change),
    });
    this.continuity?.created(page.state, view.webContents);
    this.#views.attach(view);
    view.setVisible(false);
    // New pages start blank for DevTools; a released page reloads its own checked address.
    if (!navigation?.byUser)
      void view.webContents
        .loadURL(navigation === undefined ? page.state.url : 'about:blank')
        .catch(() => undefined);
    this.#emit(page);
    return page;
  }

  /** Over the limit, the page used longest ago that is not on screen is released. */
  #evict(): void {
    while (this.#pages.size >= this.#limit) {
      // A page the user handed over stays: the model reaches it by its id.
      const candidates = [...this.#pages.values()].filter(
        (page) =>
          !page.shown &&
          !page.state.agentActive &&
          page.state.assist === undefined &&
          page.state.handedAs === undefined,
      );
      const oldest = candidates.sort((a, b) => a.lastUsed - b.lastUsed)[0];
      if (oldest === undefined) return;
      this.#close(oldest, '为节省内存已关闭这个页面，再次打开即可');
      const resume = this.continuity?.tabs.released(oldest.state) ?? oldest.state;
      this.#released.remember(resume, oldest.access);
    }
  }

  #close(page: Page, why: string | undefined): void {
    if (this.#pages.get(page.key) !== page) return;
    this.continuity?.gone(page.state, page.view.webContents);
    this.#pages.delete(page.key);
    this.#views.detach(page.view);
    if (!page.view.webContents.isDestroyed()) page.view.webContents.close();
    page.state = {
      ...page.state,
      closed: true,
      loading: false,
      agentActive: false,
      notice: why === undefined ? undefined : { kind: 'closed', text: why },
    };
    this.#emit(page);
  }

  #update(page: Page, change: Partial<BrowserPageState>): void {
    if (this.#pages.get(page.key) !== page) return;
    page.state = { ...page.state, ...change };
    if (!page.view.webContents.isDestroyed()) page.state.title ||= page.view.webContents.getTitle();
    this.#emit(page);
  }

  #emit(page: Page): void {
    for (const listener of this.#listeners) listener({ ...page.state });
  }
}

const driven = (page: Page): boolean =>
  page.state.pageId === MODEL_PAGE_ID || page.state.handedAs !== undefined;
