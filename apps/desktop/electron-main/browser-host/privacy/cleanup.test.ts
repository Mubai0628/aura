// @vitest-environment node
import type { Session } from 'electron';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { it, expect, vi } from 'vitest';
import type { BrowserPages } from '../pages.js';
import type { TabKeeper } from '../recovery/tabs.js';
import type { LoginForms } from './forms.js';
import { SiteCleanup } from './cleanup.js';
import { AccountManager } from './manager.js';

const origin = 'https://shop.example.test';
it.each([
  ['tabs', '尚未清理站点数据'],
  ['storage', '浏览器未确认清理结果'],
  ['flush', '未能确认登录状态已写入磁盘'],
  ['catalog', '站点列表未能保存'],
])(
  'reports what is known after a failure at %s and drops the old authorization',
  async (stage, expected) => {
    const root = await mkdtemp(join(tmpdir(), 'aura-clear-site-'));
    try {
      let fail = true;
      const steps: string[] = [];
      const complete = (name: string) => {
        steps.push(name);
        if (fail && stage === name) throw Error('fixture private details');
      };
      const profile = {
        clearData: async () => complete('storage'),
        cookies: { flushStore: async () => complete('flush') },
      } as unknown as Session;
      const pages = {
        onState: vi.fn(),
        onShown: vi.fn(),
        setUserControl: vi.fn(),
        contents: () => ({ id: 101 }),
        documentId: () => 'synthetic-document',
        close: vi.fn(),
      } as unknown as BrowserPages;
      const keeper = {
        sites: () => [origin],
        byDomain: () => [{ sessionId: 'test-session', pageId: 'test-page' }],
        closeGroup: async () => complete('tabs'),
      } as unknown as TabKeeper;
      const seal = {
        isEncryptionAvailable: () => true,
        encryptStringAsync: async (value: string) => {
          complete('catalog');
          return Buffer.from(value).reverse();
        },
        decryptStringAsync: async (data: Buffer) => ({
          result: Buffer.from(data).reverse().toString('utf8'),
        }),
      };
      const sites = new SiteCleanup(profile, pages, keeper, root, seal);
      const manager = new AccountManager({} as LoginForms, sites, pages, profile, root, seal);
      const id = (await sites.preview(origin)).id;
      const answer = await manager.run({ kind: 'clear', id });
      expect(answer.ok).toBe(false);
      expect(JSON.stringify(answer)).not.toContain('fixture private details');
      if (!answer.ok) expect(answer.message).toContain(expected);
      expect(steps.at(-1)).toBe(stage);
      expect(sites.active).toBe(false);
      fail = false;
      await expect(sites.apply(id)).rejects.toThrow('browser.preview_stale');
      if (stage === 'flush' || stage === 'catalog') {
        await sites.flush();
        expect(steps.at(-1)).toBe('catalog');
      }
      const next = await sites.preview(origin);
      await expect(manager.run({ kind: 'clear', id: next.id })).resolves.toMatchObject({
        ok: true,
      });
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  },
);
