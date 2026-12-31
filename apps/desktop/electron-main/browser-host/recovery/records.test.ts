// @vitest-environment node
import { afterEach, beforeEach, expect, it } from 'vitest';
import { mkdtemp, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { safeReopen } from './address.js';
import { TabRecords, type SessionTabs } from './records.js';

const session = 'test-session';
const origin = 'https://review.example.test';
const seal = {
  isEncryptionAvailable: () => true,
  encryptStringAsync: async (value: string) => Buffer.from(value).reverse(),
  decryptStringAsync: async (value: Buffer) => ({
    result: Buffer.from(value).reverse().toString('utf8'),
  }),
};
let root: string;
const store = () => new TabRecords(root, seal);
const sample = (revision: number): SessionTabs => ({
  sessionId: session,
  revision,
  shown: 'page-a',
  highWater: 4,
  tabs: [
    { pageId: 'page-a', url: origin + '/queue', site: origin, y: revision * 100, x: 0 },
    { pageId: 'model', url: origin + '/pending?page=2', site: origin, y: 12, x: 0 },
  ],
});
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'aura-browser-'));
});
afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});

it('only retains unambiguous read addresses and explicitly safe filters', () => {
  expect(safeReopen(origin + '/pending?page=2&status=pending', 'GET')).toBe(
    origin + '/pending?page=2&status=pending',
  );
  for (const address of [
    'file:///C:/x.html',
    'data:text/plain,x',
    origin + '/account?apiKey=private',
    origin + '/pending?redirect=elsewhere',
    origin + '/#token=x',
    origin + '/signout',
    origin + '/execute/one',
    origin + '/one-time/secret',
    origin + '/checkout/pay',
    origin + '/%64elete/2',
    origin + '/some-action?download=1',
    'https://user:pass@review.example.test',
  ])
    expect(safeReopen(address, 'GET')).toBeUndefined();
  expect(safeReopen(origin + '/queue', 'POST')).toBeUndefined();
  expect(safeReopen(origin + '/queue', undefined)).toBeUndefined();
});
it('survives a torn last save, and never reopens a closed tab or a deleted session from a fallback', async () => {
  const first = store();
  await first.write(sample(1));
  await first.write(sample(2));
  const main = (await readdir(root)).find((n) => n.endsWith('.tabs'))!;
  expect(main).toBeTruthy();
  await writeFile(join(root, main), 'bad');
  expect((await store().readAll())[0]).toEqual(sample(1));
  const closed = { ...sample(3), tabs: sample(3).tabs.slice(0, 1) };
  await first.write(closed, true);
  await first.write(sample(2));
  expect((await store().readAll())[0]).toEqual(closed);
  await writeFile(join(root, main), 'bad');
  expect((await store().readAll()).flatMap((s) => s.tabs.map((t) => t.pageId))).not.toContain(
    'model',
  );
  await first.remove(session, 4);
  await first.write(sample(3));
  expect(await store().readAll()).toEqual([]);
});
it('keeps session identity, refuses unexpected signed URLs and never persists an old handoff grant', async () => {
  const records = store();
  const both = [sample(1), { ...sample(1), sessionId: 'test-second' }];
  await Promise.all(both.map((t) => records.write(t)));
  expect(await store().readAll()).toEqual(expect.arrayContaining(both));
  const unsafe = sample(2);
  unsafe.tabs[0]!.url = origin + '/pending?token=secret';
  await expect(records.write(unsafe)).rejects.toThrow();
  const handed = sample(2);
  Object.assign(handed.tabs[1]!, { handedAs: 'p4' });
  await expect(records.write(handed)).rejects.toThrow();
  await records.remove(session, 3);
  expect(await store().readAll()).toEqual([both[1]]);
});
