// @vitest-environment node
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { shell, type BrowserWindow, type IpcMainInvokeEvent } from 'electron';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { CoreSupervisor } from './core-supervisor.js';
import { parseMemoryResult } from '../shared/memory-validation.js';
import { dispatchMemoryCommand } from './memory-requests.js';

vi.mock('electron', () => ({
  shell: { openPath: vi.fn(async () => '') },
  dialog: { showSaveDialog: vi.fn() },
}));
beforeEach(() => vi.clearAllMocks());

const roots: string[] = [];
afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
});

test('Main opens the personal instructions directory supplied by Core', async () => {
  const root = await mkdtemp(join(tmpdir(), 'aura-personal-instructions-'));
  roots.push(root);
  const identity = { volume_serial_number: '10', file_id: 'a'.repeat(32) };
  const release = vi.fn();
  const hold = vi.fn(() => ({ path: root, release }));
  const memory = vi.fn(async () => ({ directory: root, directory_identity: identity }));
  const supervisor = { domains: { memory } } as unknown as CoreSupervisor;
  const result = await dispatchMemoryCommand(
    {} as IpcMainInvokeEvent,
    'memory.instructions.open_directory',
    {},
    supervisor,
    () => ({}) as BrowserWindow,
    hold,
  );
  expect(hold).toHaveBeenCalledWith(root, identity);
  expect(release).toHaveBeenCalledOnce();
  expect(result).toEqual({ completed: true, message: '已打开数据文件夹。' });
  expect(memory).toHaveBeenCalledWith('memory.instructions.get', {});
  expect(shell.openPath).toHaveBeenCalledWith(root);
});

test.each(['memory.instructions.open_directory', 'memory.vault.open_directory'] as const)(
  '%s refuses to open a folder when its current identity differs from Core',
  async (command) => {
    const root = await mkdtemp(join(tmpdir(), 'aura-folder-identity-'));
    roots.push(root);
    const directory_identity = { volume_serial_number: '10', file_id: 'a'.repeat(32) };
    const memory = vi.fn(async () => ({
      directory: root,
      directory_identity,
      vaults: [{ scope: 'global', exists: true, directory: root, directory_identity }],
    }));
    const holdMemoryDirectory = vi.fn(() => {
      throw new Error('directory identity changed');
    });
    const supervisor = { domains: { memory } } as unknown as CoreSupervisor;
    const result = await dispatchMemoryCommand(
      {} as IpcMainInvokeEvent,
      command,
      command === 'memory.vault.open_directory' ? { scope: 'global' } : {},
      supervisor,
      () => ({}) as BrowserWindow,
      holdMemoryDirectory,
    );
    expect(result).toMatchObject({ completed: false });
    expect(shell.openPath).not.toHaveBeenCalled();
    expect(holdMemoryDirectory).toHaveBeenCalledWith(root, directory_identity);
  },
);

test('the wire projection accepts a typed Core directory identity and the older absent field', () => {
  const base = {
    directory: 'fixture',
    content: null,
    hash: null,
    previous_hash: null,
    issue: null,
    can_edit: true,
  };
  const id = { volume_serial_number: '10', file_id: 'a'.repeat(32) };
  expect(parseMemoryResult('memory.instructions.get', base)).toEqual(base);
  expect(
    parseMemoryResult('memory.instructions.get', { ...base, directory_identity: id })
      .directory_identity,
  ).toEqual(id);
  expect(() =>
    parseMemoryResult('memory.instructions.get', {
      ...base,
      directory_identity: { ...id, file_id: 12 },
    }),
  ).toThrow();
});
