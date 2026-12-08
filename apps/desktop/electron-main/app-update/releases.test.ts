import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { ReleaseNotes } from './releases.js';

let folder: string;
beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), 'aura-release-notes-'));
});
afterEach(() => rm(folder, { recursive: true, force: true }));

const entry = (version: string, over: Record<string, unknown> = {}) => ({
  tag_name: `v${version}`,
  draft: false,
  prerelease: false,
  published_at: '2026-11-25T15:05:03Z',
  body: `- 新增 ${version}`,
  assets: [],
  ...over,
});
const listing = [
  entry('0.3.9'),
  entry('0.10.0'),
  entry('0.11.0', { prerelease: true }),
  entry('0.12.0', { draft: true }),
  entry('0.4.0', { body: null }),
  { tag_name: 'nightly', body: 'x' },
];
const notes = (current: string, fetched?: () => Promise<unknown>) =>
  new ReleaseNotes({ folder: join(folder, 'updates'), current, listing: fetched });

test('the published versions that say something are kept, newest first', async () => {
  const kept = notes('0.3.9');
  await kept.keep(listing);
  const { releases, failed } = await notes('0.3.9').read(false);
  expect(failed).toBe(false);
  expect(releases).toEqual([
    { version: '0.10.0', published_at: '2026-11-25T15:05:03Z', notes: '- 新增 0.10.0' },
    { version: '0.3.9', published_at: '2026-11-25T15:05:03Z', notes: '- 新增 0.3.9' },
  ]);
});

test('the list is fetched once when this version is not in it, and again when asked', async () => {
  const fetched = vi.fn(async () => listing as unknown);
  const service = notes('0.3.9', fetched);
  expect((await service.read(false)).releases).toHaveLength(2);
  await service.read(false);
  expect(fetched).toHaveBeenCalledTimes(1);
  const development = notes('0.5.0', fetched);
  await development.read(false);
  await development.read(false);
  expect(fetched).toHaveBeenCalledTimes(2);
  await development.read(true);
  expect(fetched).toHaveBeenCalledTimes(3);
});

test('a list that cannot be fetched leaves what was kept, and the next look tries again', async () => {
  await notes('0.3.9').keep([entry('0.3.9')]);
  let online = false;
  const service = notes('0.10.0', async () => {
    if (!online) throw new Error('offline');
    return listing;
  });
  expect(await service.read(false)).toMatchObject({
    failed: true,
    releases: [{ version: '0.3.9' }],
  });
  online = true;
  expect(await service.read(false)).toMatchObject({
    failed: false,
    releases: [{ version: '0.10.0' }, { version: '0.3.9' }],
  });
});

test('a list with nothing to say does not replace what was kept', async () => {
  const service = notes('0.3.9');
  await service.keep([entry('0.3.9')]);
  await service.keep([]);
  await service.keep({ message: 'rate limited' });
  const file = await readFile(join(folder, 'updates', 'releases.json'), 'utf8');
  expect(JSON.parse(file)).toHaveLength(1);
});
