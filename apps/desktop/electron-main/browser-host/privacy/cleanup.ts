import { randomUUID } from 'node:crypto';
import type { Session } from 'electron';
import { webOrigin, type CleanupPreview } from '../../../shared/browser-privacy.js';
import { LocalRecord, SerialWork, type UserProtection } from '../local-record.js';
import type { BrowserPages } from '../pages.js';
import type { TabKeeper } from '../recovery/tabs.js';
import { siteDomain, sharingOrigins } from './origins.js';

const catalog = 'sites.v1';
const maxSites = 512;

const interrupted = {
  tabs: '部分标签的关闭状态未确认。尚未清理站点数据，请核对标签后重试。',
  storage: '浏览器未确认清理结果，部分数据可能已移除。请核对登录状态和站点数据后重试。',
  flush: '浏览器已完成清理，但未能确认登录状态已写入磁盘。重新打开后请检查登录状态。',
  catalog: '已清除站点数据，但站点列表未能保存。下次打开设置时可能仍会看到原站点。',
};
export class CleanupInterrupted extends Error {
  constructor(stage: keyof typeof interrupted) {
    super(interrupted[stage]);
  }
}

export class SiteCleanup {
  readonly #profile: Session;
  readonly #tabs: TabKeeper;
  readonly #pages: BrowserPages;
  readonly #sites = new Set<string>();
  readonly #file: LocalRecord;
  readonly #queue = new SerialWork();
  readonly #ready: Promise<void>;
  #dirty = false;
  #timer?: NodeJS.Timeout;
  #active: { domain: string; ids: Set<number> } | undefined;
  #proposal: { view: CleanupPreview; key: string; deadline: number } | undefined;

  constructor(
    profile: Session,
    pages: BrowserPages,
    tabs: TabKeeper,
    root: string,
    seal: UserProtection,
  ) {
    this.#profile = profile;
    this.#pages = pages;
    this.#tabs = tabs;
    this.#file = new LocalRecord(root, seal);
    this.#ready = this.#file
      .get(catalog)
      .then((sites) => {
        if (Array.isArray(sites))
          for (const site of sites.slice(-maxSites))
            if (typeof site === 'string' && webOrigin(site) === site) this.#sites.add(site);
      })
      .catch(() => undefined);
    pages.onState((state) => {
      const origin = webOrigin(state.url);
      if (
        !origin ||
        state.closed ||
        state.loading ||
        this.#sites.has(origin) ||
        this.paused(origin)
      )
        return;
      if (this.#sites.size >= maxSites) this.#sites.delete(this.#sites.values().next().value!);
      this.#sites.add(origin);
      this.#dirty = true;
      clearTimeout(this.#timer);
      this.#timer = setTimeout(() => void this.flush().catch(() => undefined), 900);
    });
  }
  flush() {
    return this.#queue.run(async () => {
      await this.#ready;
      if (!this.#dirty) return;
      this.#dirty = false;
      try {
        await this.#file.put(catalog, Array.from(this.#sites).slice(-maxSites));
      } catch (error) {
        this.#dirty = true;
        throw error;
      }
    });
  }
  async known() {
    await this.#ready;
    return [...new Set([...this.#sites, ...this.#tabs.sites()])].sort();
  }
  paused(url: string, id?: number) {
    if (!this.#active) return false;
    const current = webOrigin(url);
    return (
      !this.#active.domain ||
      !!(id && this.#active.ids.has(id)) ||
      !!(current && siteDomain(current) === this.#active.domain)
    );
  }
  get active() {
    return !!this.#active;
  }
  async #scope(origin: string | null) {
    const domain = origin ? siteDomain(origin) : '';
    const sites = await this.known();
    const affected = origin ? sharingOrigins(origin, sites) : sites;
    const tabs = this.#tabs.byDomain(domain);
    const key = JSON.stringify([
      origin,
      affected,
      tabs.map((tab) => [
        tab.sessionId,
        tab.pageId,
        this.#pages.documentId(tab.sessionId, tab.pageId),
      ]),
    ]);
    return { key, tabs, affected, domain };
  }
  async preview(origin: string | null): Promise<CleanupPreview> {
    const { key, affected, tabs, domain } = await this.#scope(origin);
    const view = { origin, domain, tabs: tabs.length, affected, id: randomUUID() };
    this.#proposal = { view, key, deadline: Date.now() + 60_000 };
    return view;
  }
  async apply(id: string) {
    const preview = this.#proposal;
    if (!preview || this.#active || preview.view.id !== id || Date.now() >= preview.deadline)
      throw Error('browser.preview_stale');
    this.#proposal = undefined;
    const { origin } = preview.view;
    const { key, tabs, domain } = await this.#scope(origin);
    if (this.#active || key !== preview.key || Date.now() >= preview.deadline)
      throw Error('browser.preview_stale');
    const ids = new Set<number>();
    for (const tab of tabs) {
      const view = this.#pages.contents(tab.sessionId, tab.pageId);
      if (view) ids.add(view.id);
    }
    this.#active = { domain, ids };
    let stage: keyof typeof interrupted = 'tabs';
    try {
      // Revoke old references and persist closures first. Native views cannot repopulate
      // the cleared profile behind the confirmation panel.
      for (const { sessionId, pageId } of tabs) this.#pages.setUserControl(sessionId, pageId, true);
      await this.#tabs.closeGroup(tabs);
      for (const { sessionId, pageId } of tabs) this.#pages.close(sessionId, pageId);
      stage = 'storage';
      if (origin) {
        await this.#profile.clearData({
          origins: [origin],
          originMatchingMode: 'third-parties-included',
        });
        this.#sites.delete(origin);
      } else {
        await this.#profile.clearData();
        this.#sites.clear();
      }
      this.#dirty = true;
      stage = 'flush';
      await this.#profile.cookies.flushStore();
      stage = 'catalog';
      await this.flush();
    } catch {
      throw new CleanupInterrupted(stage);
    } finally {
      this.#active = undefined;
    }
  }
}
