// @vitest-environment node
import { mkdtemp, mkdir, rename, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { it, expect } from 'vitest';
import { LocalRecord, bindBrowserStorage } from './local-record.js';

const protection = {
  isEncryptionAvailable: () => true,
  encryptStringAsync: async (text: string) => Buffer.from(text).reverse(),
  decryptStringAsync: async (data: Buffer) => ({
    result: Buffer.from(data).reverse().toString('utf8'),
  }),
};
it('retains the binding when data and UI are moved together but rejects a different installation or another data store', async () => {
  const base = await mkdtemp(join(tmpdir(), 'aura-profile-key-'));
  try {
    const source = join(base, 'default');
    const moved = join(base, 'relocated');
    const other = join(base, 'other');
    const install = join(base, 'app', 'AuraLauncher.exe');
    const open = (ui: string, data: string, owner = install) =>
      new LocalRecord(
        join(ui, 'profile', 'browser-state'),
        bindBrowserStorage(protection, { dataRoot: join(data, 'data'), installation: owner }),
      );
    for (const path of [source, other]) await mkdir(join(path, 'data'), { recursive: true });
    await open(source, source).put('catalog.v1', ['test']);
    await rename(source, moved);
    await expect(open(moved, moved).get('catalog.v1')).resolves.toEqual(['test']);
    await expect(open(moved, other).get('catalog.v1')).rejects.toThrow();
    await expect(
      open(moved, moved, join(base, 'second', 'AuraLauncher.exe')).get('catalog.v1'),
    ).rejects.toThrow();
  } finally {
    await rm(base, { recursive: true, force: true });
  }
});
