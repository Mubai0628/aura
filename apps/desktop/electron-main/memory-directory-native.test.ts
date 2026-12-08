// @vitest-environment node
import { mkdtemp, mkdir, rename, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { expect, test } from 'vitest';
import { bindMemoryDirectory } from './main-pipe-bridge.js';

test('a verified directory and its parent keep their identities through the shell handoff', async () => {
  const binary = resolve(
    import.meta.dirname,
    '../native/aura-main-pipe/build/Release/aura_main_pipe.node',
  );
  const addon = createRequire(import.meta.url)(binary) as {
    holdDirectory(path: string): {
      volume_serial_number: string;
      file_id: string;
      path: string;
      release(): void;
    };
  };
  const root = await mkdtemp(join(tmpdir(), 'aura-held-directory-'));
  const parent = join(root, 'folder');
  const directory = join(parent, 'leaf');
  try {
    await mkdir(directory, { recursive: true });
    const held = addon.holdDirectory(directory);
    try {
      expect(held.file_id).toMatch(/^[0-9a-f]{32}$/u);
      expect(held.volume_serial_number).toMatch(/^[0-9]+$/u);
      await expect(rename(directory, join(parent, 'other'))).rejects.toThrow();
      await expect(rename(parent, join(root, 'other'))).rejects.toThrow();
    } finally {
      held.release();
    }
    await rename(directory, join(parent, 'moved'));
    await mkdir(directory);
    expect(() => bindMemoryDirectory(binary, directory, held)).toThrow('identity changed');
    const replacement = addon.holdDirectory(directory);
    try {
      expect(replacement.file_id).not.toBe(held.file_id);
      bindMemoryDirectory(binary, directory, replacement).release();
    } finally {
      replacement.release();
    }
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
