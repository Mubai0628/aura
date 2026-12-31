import { createHash } from 'node:crypto';
import { readdir, unlink } from 'node:fs/promises';
import { join } from 'node:path';
import { webOrigin } from '../../../shared/browser-privacy.js';
import { LocalRecord, SerialWork, absent, type UserProtection } from '../local-record.js';
import { safeReopen, rememberablePath } from './address.js';

export interface SavedTab {
  pageId: string;
  url?: string;
  site?: string;
  formerId?: string;
  formerOrigin?: string;
  local?: { path: string; fingerprint: string };
  x: number;
  y: number;
}
export interface SessionTabs {
  sessionId: string;
  workspaceId?: string;
  revision: number;
  highWater: number;
  shown?: string;
  tabs: SavedTab[];
}

const fileKey = (id: string) => createHash('sha256').update(id).digest('hex');
const keyId = (value: unknown): value is string =>
  typeof value === 'string' && /^[a-zA-Z0-9_-]{1,80}$/u.test(value);
function fields(input: unknown, keys: string[]): input is Record<string, unknown> {
  return (
    typeof input === 'object' &&
    input !== null &&
    !Array.isArray(input) &&
    Object.keys(input).every((k) => keys.includes(k))
  );
}
const number = (x: unknown): x is number => Number.isSafeInteger(x) && Number(x) >= 0;
function validTab(tab: unknown, highest: number): tab is SavedTab {
  if (
    !fields(tab, ['pageId', 'url', 'site', 'formerId', 'formerOrigin', 'local', 'x', 'y']) ||
    !keyId(tab.pageId)
  )
    return false;
  if (!number(tab.x) || !number(tab.y) || Math.max(tab.x, tab.y) > 100_000_000) return false;
  if (
    tab.formerId !== undefined &&
    (typeof tab.formerId !== 'string' ||
      !/^p[1-9]\d{0,9}$/u.test(tab.formerId) ||
      Number(tab.formerId.slice(1)) > highest ||
      tab.pageId === 'model')
  )
    return false;
  if (
    tab.formerOrigin !== undefined &&
    (!tab.formerId || webOrigin(tab.formerOrigin) !== tab.formerOrigin)
  )
    return false;
  if (tab.site !== undefined && webOrigin(tab.site) !== tab.site) return false;
  if (tab.local !== undefined) {
    return (
      tab.url === undefined &&
      tab.site === undefined &&
      fields(tab.local, ['path', 'fingerprint']) &&
      typeof tab.local.path === 'string' &&
      rememberablePath(tab.local.path) &&
      typeof tab.local.fingerprint === 'string' &&
      /^[a-f0-9]{64}$/u.test(tab.local.fingerprint)
    );
  }
  if (tab.url !== undefined)
    return (
      typeof tab.url === 'string' &&
      tab.site === webOrigin(tab.url) &&
      safeReopen(tab.url, 'GET') === tab.url
    );
  return tab.x === 0 && tab.y === 0;
}

function validated(record: unknown, file: string): SessionTabs {
  if (
    !fields(record, ['revision', 'sessionId', 'workspaceId', 'highWater', 'shown', 'tabs']) ||
    !keyId(record.sessionId) ||
    fileKey(record.sessionId) !== file ||
    (record.workspaceId !== undefined && !keyId(record.workspaceId)) ||
    !number(record.revision) ||
    record.revision < 1 ||
    !number(record.highWater) ||
    !Array.isArray(record.tabs) ||
    record.tabs.length > 128
  )
    throw Error('browser.invalid_tab_record');
  const high = record.highWater;
  const tabs = record.tabs as SavedTab[];
  const pages = new Set<string>(),
    former = new Set<string>();
  for (const tab of tabs) {
    if (!validTab(tab, high) || pages.has(tab.pageId) || (tab.formerId && former.has(tab.formerId)))
      throw Error('browser.invalid_tab_record');
    pages.add(tab.pageId);
    if (tab.formerId) former.add(tab.formerId);
  }
  if (record.shown !== undefined && (!keyId(record.shown) || !pages.has(record.shown)))
    throw Error('browser.invalid_tab_record');
  return record as unknown as SessionTabs;
}

/** A fence is committed ahead of every revocation. If the subsequent write is
 * interrupted the previous encrypted copy cannot resurrect a closed page. */
export class TabRecords {
  readonly #root: string;
  readonly #local: LocalRecord;
  readonly #queue = new SerialWork();
  constructor(root: string, seal: UserProtection) {
    this.#root = root;
    this.#local = new LocalRecord(root, seal, 1_048_576);
  }
  async #floor(key: string) {
    const value = await this.#local.get(key + '.floor');
    if (value === undefined) return 0;
    if (!number(value)) throw Error('browser.invalid_tab_fence');
    return value;
  }
  async #read(key: string, floor: number): Promise<SessionTabs | undefined> {
    for (const suffix of ['.tabs', '.prior']) {
      const record = await this.#local.get(key + suffix).catch(() => undefined);
      if (record === undefined) continue;
      try {
        const saved = validated(record, key);
        if (saved.revision >= floor) return saved;
      } catch {
        continue;
      }
    }
    return undefined;
  }
  readAll(): Promise<SessionTabs[]> {
    return this.#queue.run(async () => {
      const entries = await readdir(this.#root).catch((error: unknown) => {
        if (absent(error)) return [];
        throw error;
      });
      const found: SessionTabs[] = [];
      for (const file of entries) {
        if (!/^[a-f0-9]{64}\.floor$/u.test(file)) continue;
        const key = file.slice(0, -6);
        const floor = await this.#floor(key).catch(() => undefined);
        if (floor === undefined || floor === 0) continue;
        const tabs = await this.#read(key, floor);
        if (tabs) found.push(tabs);
      }
      return found;
    });
  }
  write(record: SessionTabs, revoke = false): Promise<void> {
    const snapshot = structuredClone(record);
    return this.#queue.run(async () => {
      const key = fileKey(snapshot.sessionId);
      validated(snapshot, key);
      const floor = await this.#floor(key);
      if (snapshot.revision < floor) return;
      const previous = await this.#read(key, floor);
      if (previous && snapshot.revision <= previous.revision) return;
      const protectedChange =
        revoke ||
        !previous ||
        previous.highWater !== snapshot.highWater ||
        previous.tabs.some((old) => !snapshot.tabs.some((tab) => tab.pageId === old.pageId));
      if (protectedChange) {
        await this.#local.put(key + '.floor', snapshot.revision);
      } else {
        await this.#local.put(key + '.prior', previous);
      }
      await this.#local.put(key + '.tabs', snapshot);
      if (protectedChange) await this.#local.put(key + '.prior', snapshot);
    });
  }
  remove(sessionId: string, revision: number): Promise<void> {
    return this.#queue.run(async () => {
      if (!keyId(sessionId) || !number(revision)) throw Error('browser.invalid_tab_fence');
      const key = fileKey(sessionId);
      const floor = await this.#floor(key);
      const current = await this.#read(key, floor);
      await this.#local.put(key + '.floor', Math.max(floor, revision, current?.revision ?? 0) + 1);
      for (const suffix of ['.tabs', '.prior']) {
        await unlink(join(this.#root, key + suffix)).catch((err: unknown) => {
          if (!absent(err)) throw err;
        });
      }
    });
  }
  settled() {
    return this.#queue.settled();
  }
}
