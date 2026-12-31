import type { IpcMain, WebContents } from 'electron';
import { MODEL_PAGE_ID, type BrowserPageState } from '../../../shared/browser-api.js';
import { webOrigin, type BrowserTarget } from '../../../shared/browser-privacy.js';
import type { BrowserPages, BrowserRequest, PageContents } from '../pages.js';
import { navigationVerdict, type PageAccess } from '../policy.js';
import { siteDomain } from '../privacy/origins.js';
import { safeReopen, rememberablePath } from './address.js';
import { type CurrentCore, type VerifiedFile, localPage } from './local.js';
import { samplePosition, sendPosition, trackPosition } from './position.js';
import { type SavedTab, type SessionTabs, type TabRecords } from './records.js';

type Status = 'closed' | 'live' | 'restored' | 'awaiting-user' | 'invalid';
const key = (session: string, page: string) => session + '\0' + page;
type Startup = (page: BrowserPageState) => void;

function projected(sessionId: string, tab: SavedTab, shown?: string): BrowserPageState {
  return {
    sessionId,
    pageId: tab.pageId,
    url: tab.url ?? tab.site ?? 'about:blank',
    title: tab.site ? new URL(tab.site).host : tab.local ? '工作区网页' : '需要重新打开',
    loading: false,
    canGoBack: false,
    canGoForward: false,
    closed: false,
    agentActive: false,
    userInControl: !!tab.formerId,
    priorHandoff: !!tab.formerId,
    recovery: shown === tab.pageId ? 'active' : 'background',
  };
}

export class TabKeeper {
  readonly #pages: BrowserPages;
  readonly #store: TabRecords;
  readonly #core: CurrentCore;
  readonly #sessions = new Map<string, SessionTabs>();
  readonly #scheduled = new Map<string, NodeJS.Timeout>();
  readonly #cold = new Set<string>();
  readonly #closed = new Set<string>();
  readonly #opening = new Map<string, Promise<Status>>();
  readonly #dirty = new Set<string>();
  readonly #requests = new WeakMap<PageContents, { url: string; method?: string | undefined }>();
  readonly #loading = new Set<string>();
  readonly #resumed = new WeakSet<PageContents>();
  readonly #files = new WeakMap<PageContents, { url: string; path: string; fingerprint: string }>();
  resumed(contents: PageContents) {
    return this.#resumed.has(contents);
  }
  #initializing: Promise<void> | undefined;
  #restored = false;
  #publish: Startup | undefined;
  constructor(pages: BrowserPages, store: TabRecords, core: CurrentCore, ipc: IpcMain) {
    this.#pages = pages;
    this.#store = store;
    this.#core = core;
    pages.onShown((session, page) => {
      const row = this.#sessions.get(session);
      if (row && row.shown !== page && this.#tab(session, page)) {
        row.shown = page;
        this.#schedule(row);
      }
    });
    pages.onState((state) => {
      if (state.closed || !state.handedAs) return;
      const row = this.#sessions.get(state.sessionId);
      const tab = this.#tab(state.sessionId, state.pageId);
      if (!row || !tab || tab.formerId === state.handedAs) return;
      tab.formerId = state.handedAs;
      const owner = webOrigin(state.url);
      if (owner) tab.formerOrigin = owner;
      else delete tab.formerOrigin;
      row.highWater = Math.max(row.highWater, Number(state.handedAs.slice(1)));
      this.#schedule(row);
    });
    trackPosition(ipc, pages, (s, p, x, y) => this.#position(s, p, x, y));
  }
  #tab(session: string, page: string) {
    return this.#sessions.get(session)?.tabs.find((tab) => tab.pageId === page);
  }
  async prepare(publish: Startup) {
    if (this.#restored || !this.#pages.policy.enabled || !this.#core()) return;
    if (this.#initializing) return this.#initializing;
    this.#publish = publish;
    this.#initializing = (async () => {
      const saved = await this.#store.readAll();
      const valid = saved.length ? await this.#workspaces() : new Map<string, string>();
      const pending: BrowserPageState[] = [];
      for (const row of saved) {
        if (
          !row.workspaceId ||
          valid.get(row.sessionId) !== row.workspaceId ||
          this.#sessions.has(row.sessionId)
        )
          continue;
        this.#sessions.set(row.sessionId, row);
        for (const tab of row.tabs) {
          this.#cold.add(key(row.sessionId, tab.pageId));
          pending.push(projected(row.sessionId, tab, row.shown));
        }
      }
      this.#restored = true;
      if (this.#pages.policy.enabled) pending.forEach(publish);
    })();
    try {
      await this.#initializing;
    } finally {
      this.#initializing = undefined;
    }
  }
  async #workspaces() {
    const snapshot = await this.#core()?.refreshWorkspaceSessionSnapshot();
    if (!snapshot) throw Error('browser.core_unavailable');
    return new Map<string, string>(
      snapshot.payload.sessions.map((s) => [s.session_id, s.workspace_id]),
    );
  }
  states() {
    const live = this.#pages.states();
    if (!this.#pages.policy.enabled) return live;
    const byKey = new Map(live.map((t) => [key(t.sessionId, t.pageId), t]));
    const ordered: BrowserPageState[] = [];
    for (const row of this.#sessions.values())
      for (const tab of row.tabs) {
        const id = key(row.sessionId, tab.pageId);
        const state = byKey.get(id);
        if (state) {
          ordered.push(state);
          byKey.delete(id);
        } else if (this.#cold.has(id)) ordered.push(projected(row.sessionId, tab, row.shown));
      }
    return ordered.concat(Array.from(byKey.values()));
  }
  highWater(session: string) {
    return this.#sessions.get(session)?.highWater ?? 0;
  }
  needsHandoff(session: string, page: string) {
    return !!this.#tab(session, page)?.formerId;
  }
  regrant(session: string, page: string) {
    const tab = this.#tab(session, page);
    if (
      !tab?.formerId ||
      !tab.formerOrigin ||
      tab.formerOrigin !== webOrigin(this.#pages.state(session, page)?.url)
    )
      return;
    return Number(tab.formerId.slice(1));
  }
  sites() {
    return Array.from(this.#sessions.values()).flatMap((s) =>
      s.tabs.flatMap((tab) => (tab.site ? [tab.site] : [])),
    );
  }
  byDomain(domain: string): BrowserTarget[] {
    return Array.from(this.#sessions.values()).flatMap((row) =>
      row.tabs.flatMap((tab) => {
        const site = webOrigin(this.#pages.state(row.sessionId, tab.pageId)?.url) ?? tab.site;
        return !domain || (site && siteDomain(site) === domain)
          ? [{ sessionId: row.sessionId, pageId: tab.pageId }]
          : [];
      }),
    );
  }
  released(state: BrowserPageState): BrowserPageState {
    const tab = this.#tab(state.sessionId, state.pageId);
    // A workspace URL must be reconstructed under current permissions even on an
    // in-process eviction. Never replay a raw file path as a saved web address.
    if (tab?.local && state.url.startsWith('file:'))
      this.#cold.add(key(state.sessionId, state.pageId));
    const url = tab?.url;
    return { ...state, url: url ?? 'about:blank', title: url ? state.title : '需要重新打开' };
  }

  request(contents: PageContents, request: BrowserRequest) {
    this.#requests.set(contents, { url: request.url, method: request.method });
  }
  attach({ sessionId, pageId }: BrowserTarget, contents: PageContents) {
    const row: SessionTabs = this.#sessions.get(sessionId) ?? {
      sessionId,
      revision: 0,
      highWater: 0,
      tabs: [],
    };
    if (!row.workspaceId)
      void this.#workspaces()
        .then((map) => {
          const owner = map.get(sessionId);
          if (owner && this.#sessions.get(sessionId) === row) row.workspaceId = owner;
        })
        .catch(() => undefined);
    this.#sessions.set(sessionId, row);
    const id = key(sessionId, pageId);
    this.#closed.delete(id);
    this.#cold.delete(id);
    let tab = this.#tab(sessionId, pageId);
    if (!tab) {
      tab = { pageId, x: 0, y: 0 };
      if (pageId === MODEL_PAGE_ID) row.tabs.unshift(tab);
      else row.tabs.push(tab);
      row.shown ??= pageId;
      this.#schedule(row);
    }
    const view = contents as unknown as WebContents;
    const capture = (url: string, method?: string) => {
      if (!tab || this.#pages.contents(sessionId, pageId) !== contents || !row.tabs.includes(tab))
        return;
      if (url === 'about:blank' && this.#loading.has(id)) return;
      const next = safeReopen(url, method);
      if (tab.url !== next) {
        tab.x = 0;
        tab.y = 0;
      }
      if (next) tab.url = next;
      else delete tab.url;
      const site = webOrigin(url);
      if (site) tab.site = site;
      else delete tab.site;
      const file = this.#files.get(contents);
      if (file && url === file.url) {
        if (file.fingerprint !== tab.local?.fingerprint) tab.x = tab.y = 0;
        tab.local = { path: file.path, fingerprint: file.fingerprint };
      } else {
        delete tab.local;
        if (url !== 'about:blank') this.#files.delete(contents);
      }
      this.#schedule(row);
    };
    view.on('did-navigate', (_event, url, code) => {
      const request = this.#requests.get(contents);
      const method = code >= 200 && code < 300 && request?.url === url ? request.method : undefined;
      capture(url, method);
    });
    view.on('did-navigate-in-page', (_event, url, main) => {
      if (main) capture(url, tab?.url ? 'GET' : undefined);
    });
  }
  rememberFile(session: string, page: string, workspace: string, path: string, file: VerifiedFile) {
    const contents = this.#pages.contents(session, page);
    const row = this.#sessions.get(session);
    const ref = path.replaceAll('\\', '/');
    if (!contents || !row || !rememberablePath(ref)) return;
    row.workspaceId = workspace;
    // Commit only on the matching did-navigate. A failed or replaced navigation
    // cannot leave its path attached to a different page.
    this.#files.set(contents, { url: file.url, path: ref, fingerprint: file.fingerprint });
  }
  #position(s: string, p: string, x: number, y: number) {
    const tab = this.#tab(s, p);
    if (!tab || (!tab.local && !tab.url) || (tab.x === x && tab.y === y)) return;
    tab.x = x;
    tab.y = y;
    this.#schedule(this.#sessions.get(s)!);
  }
  resume(session: string, page: string, access?: PageAccess): Promise<Status> {
    const id = key(session, page);
    const existing = this.#opening.get(id);
    if (existing) return existing;
    if (this.#closed.has(id)) return Promise.resolve('closed');
    if (!this.#cold.has(id)) return Promise.resolve('live');
    const promise = this.#activate(session, page, access).finally(() => this.#opening.delete(id));
    this.#opening.set(id, promise);
    return promise;
  }
  async #activate(session: string, page: string, requested?: PageAccess): Promise<Status> {
    const tab = this.#tab(session, page);
    const row = this.#sessions.get(session);
    const id = key(session, page);
    if (!tab || !row?.workspaceId) return 'invalid';
    const model = page === MODEL_PAGE_ID;
    if (requested && !model) return 'awaiting-user';
    const site = tab.url;
    const access: PageAccess = requested ?? {
      kind: model ? 'model' : 'user',
      readOnly: model,
      approvedHosts: [],
    };
    const local =
      tab.local && !model
        ? await localPage(this.#core, session, row.workspaceId, tab.local.path).catch(
            () => undefined,
          )
        : undefined;
    if (!this.#cold.has(id) || this.#closed.has(id) || this.#tab(session, page) !== tab)
      return 'closed';
    const file = local && local.fingerprint === tab.local?.fingerprint ? local : undefined;
    const target = file?.url ?? site;
    if (file) access.fileRoot = file.root;
    const allowed = target && navigationVerdict(this.#pages.policy, access, target).allow;
    if (!allowed && requested) return 'awaiting-user';
    this.#cold.delete(id);
    this.#loading.add(id);
    try {
      const contents = this.#pages.restore(
        session,
        page,
        access,
        allowed && target ? target : 'about:blank',
      );
      if (!contents) return 'invalid';
      this.#resumed.add(contents);
      if (!target || !allowed) {
        // did-navigate clears previous notices. Post the explanation only after
        // the inert document commits, and never onto a replacement tab.
        await contents.loadURL('about:blank').catch(() => undefined);
        if (contents !== this.#pages.contents(session, page) || !row.tabs.includes(tab))
          return 'closed';
        if (this.#pages.state(session, page)?.url === 'about:blank')
          this.#pages.markRecovered(
            session,
            page,
            !!tab.formerId,
            '上次的地址、文件或权限已变化，请重新选择页面。',
          );
        return 'awaiting-user';
      }
      this.#pages.markRecovered(session, page, !!tab.formerId);
      sendPosition(contents, tab, target);
      try {
        if (file && tab.local) {
          this.#files.set(contents, { url: file.url, ...tab.local });
          const error = this.#pages.openFile(session, page, file.url, file.root);
          if (error) return 'invalid';
        } else await contents.loadURL(target);
      } catch {
        return 'invalid';
      }
      if (contents !== this.#pages.contents(session, page) || !row.tabs.includes(tab))
        return 'closed';
      return 'restored';
    } finally {
      this.#loading.delete(id);
    }
  }
  #schedule(row: SessionTabs) {
    this.#dirty.add(row.sessionId);
    if (this.#scheduled.has(row.sessionId)) return;
    const clock = setTimeout(() => void this.commit(row.sessionId).catch(() => undefined), 400);
    this.#scheduled.set(row.sessionId, clock);
  }
  async commit(sessionId: string, protect = false) {
    clearTimeout(this.#scheduled.get(sessionId));
    this.#scheduled.delete(sessionId);
    const row = this.#sessions.get(sessionId);
    if (!row || (!protect && !this.#dirty.has(sessionId))) return;
    if (!row.workspaceId) {
      const owner = (await this.#workspaces()).get(sessionId);
      if (!owner || row !== this.#sessions.get(sessionId)) return;
      row.workspaceId = owner;
    }
    row.revision += 1;
    this.#dirty.delete(sessionId);
    try {
      await this.#store.write(row, protect);
    } catch (error) {
      this.#dirty.add(sessionId);
      throw error;
    }
  }
  async closeGroup(targets: BrowserTarget[]) {
    const sessions = new Set<string>();
    for (const { sessionId, pageId } of targets) {
      const id = key(sessionId, pageId);
      if (this.#cold.delete(id)) {
        const stale = this.#tab(sessionId, pageId);
        if (stale) this.#publish?.({ ...projected(sessionId, stale), closed: true });
      }
      this.#closed.add(id);
      const row = this.#sessions.get(sessionId);
      if (!row) continue;
      const i = row.tabs.findIndex((tab) => tab.pageId === pageId);
      if (i < 0) continue;
      row.tabs.splice(i, 1);
      if (row.shown === pageId) {
        const next = row.tabs[i] ?? row.tabs[i - 1];
        if (next) row.shown = next.pageId;
        else delete row.shown;
      }
      sessions.add(sessionId);
    }
    for (const session of sessions) await this.commit(session, true);
  }
  async remove(sessionId: string) {
    const row = this.#sessions.get(sessionId);
    clearTimeout(this.#scheduled.get(sessionId));
    this.#scheduled.delete(sessionId);
    this.#dirty.delete(sessionId);
    for (const tab of row?.tabs ?? []) this.#cold.delete(key(sessionId, tab.pageId));
    this.#sessions.delete(sessionId);
    await this.#store.remove(sessionId, (row?.revision ?? 0) + 1);
  }
  async flush() {
    for (const { sessionId, pageId } of this.#pages.states()) {
      const contents = this.#pages.contents(sessionId, pageId);
      if (!contents) continue;
      const position = await samplePosition(contents).catch(() => undefined);
      if (position) this.#position(sessionId, pageId, position.x, position.y);
    }
    for (const session of Array.from(this.#dirty)) await this.commit(session);
    await this.#store.settled();
  }
}
