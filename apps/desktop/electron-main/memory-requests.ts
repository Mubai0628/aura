import { CORE_NOT_READY_MESSAGE } from './core-unavailable.js';
import { dialog, shell, type IpcMainInvokeEvent, type BrowserWindow } from 'electron';
import type { MemoryImportPick, MemoryVaultRequest } from '@aura/contracts/generated';
import type {
  MemoryMainCommand,
  MemoryMainParams,
  MemoryCoreCommand,
  MemoryCoreParams,
} from '../shared/generated/routes.js';
import type { CoreSupervisor } from './core-supervisor.js';
import { ordinaryPath } from './folder-dialog.js';
import { bindMemoryDirectory, type HeldMemoryDirectory } from './main-pipe-bridge.js';
import { writeVaultZip } from './memory-zip.js';
import { chooseMemoryImportSources } from './memory-import-dialog.js';

/** Why the ZIP could not be written, by the file system's code; on Windows a locked target is EPERM too. */
const EXPORT_NOT_WRITTEN: Readonly<Record<string, string>> = {
  ENOSPC: '磁盘空间不够，Vault 没有导出；腾出空间后再试。',
  EBUSY: '同名 ZIP 正被其他程序打开，Vault 没有导出；关闭它或换个文件名再试。',
  EPERM:
    '没有权限写入所选位置（文件夹不允许写入，或同名 ZIP 正被其他程序打开），Vault 没有导出；请换一个文件夹或文件名再试。',
  EACCES:
    '没有权限写入所选位置（文件夹不允许写入，或同名 ZIP 正被其他程序打开），Vault 没有导出；请换一个文件夹或文件名再试。',
};

/** A known file system failure in words; any other keeps its own error. */
const exportNotWritten = (error: unknown): unknown => {
  const code = (error as { code?: unknown } | null)?.code;
  const words = typeof code === 'string' ? EXPORT_NOT_WRITTEN[code] : undefined;
  return words === undefined ? error : new Error(words);
};

type DirectoryIdentity = { volume_serial_number: string; file_id: string };
type HoldDirectory = (
  path: string,
  identity: DirectoryIdentity,
) => Pick<HeldMemoryDirectory, 'path' | 'release'>;

export const memoryCommandHandler =
  (
    core: CoreSupervisor | undefined,
    owner: (event: IpcMainInvokeEvent, purpose: string) => BrowserWindow,
    addonPath: string | undefined,
  ) =>
  (
    event: IpcMainInvokeEvent,
    command: MemoryMainCommand,
    params: MemoryMainParams[MemoryMainCommand],
  ) =>
    dispatchMemoryCommand(event, command, params, core, owner, (path, identity) =>
      bindMemoryDirectory(addonPath, path, identity),
    );

async function openVerifiedDirectory(
  path: string,
  identity: DirectoryIdentity | null | undefined,
  holdDirectory: HoldDirectory | undefined,
  description: string,
) {
  let held: ReturnType<HoldDirectory> | undefined;
  try {
    if (identity && holdDirectory) held = holdDirectory(ordinaryPath(path), identity);
  } catch {
    // An absent, replaced or busy directory requires a fresh Core snapshot.
  }
  if (!held)
    return {
      completed: false,
      message: `${description}的路径或目录身份无法核对。请检查目录是否仍然存在，刷新后重试。`,
    };
  try {
    const failure = await shell.openPath(ordinaryPath(held.path));
    return failure
      ? { completed: false, message: `无法打开${description}。请检查目录权限后重试。` }
      : { completed: true, message: `已打开${description}。` };
  } finally {
    held.release();
  }
}

export async function dispatchMemoryCommand(
  event: IpcMainInvokeEvent,
  command: MemoryMainCommand,
  params: MemoryMainParams[MemoryMainCommand],
  core: CoreSupervisor | undefined,
  owner: (event: IpcMainInvokeEvent, purpose: string) => BrowserWindow,
  holdDirectory?: HoldDirectory,
): Promise<unknown> {
  if (core === undefined) throw new Error(CORE_NOT_READY_MESSAGE);
  if (command === 'memory.import.choose') {
    const input = params as MemoryImportPick;
    const mode = input.mode ?? 'aura_native';
    const paths = await chooseMemoryImportSources(owner(event, 'Memory import'), input.kind, mode);
    return paths === null
      ? { task: null }
      : core.domains.memory('memory.import.prepare', { ...input, mode, paths });
  }
  if (command === 'memory.instructions.open_directory') {
    const view = await core.domains.memory('memory.instructions.get', {});
    return openVerifiedDirectory(
      view.directory,
      view.directory_identity,
      holdDirectory,
      '数据文件夹',
    );
  }
  if (command === 'memory.vault.open_directory' || command === 'memory.vault.export') {
    const input = params as MemoryVaultRequest;
    const status = await core.domains.memory('memory.vaults.get', {
      workspace_id: input.workspace_id ?? null,
    });
    const vault = status.vaults.find((v) => v.scope === input.scope);
    if (!vault || !vault.exists)
      return { completed: false, message: 'Vault 尚未创建；第一次写入记忆时才会创建目录。' };
    if (command === 'memory.vault.open_directory') {
      return openVerifiedDirectory(
        vault.directory,
        vault.directory_identity,
        holdDirectory,
        'Vault 目录',
      );
    }
    const selected = await dialog.showSaveDialog(owner(event, 'Memory Vault export'), {
      title: '导出记忆 Vault',
      defaultPath: `aura-${input.scope}-memories.zip`,
      filters: [{ name: 'ZIP', extensions: ['zip'] }],
      properties: ['showOverwriteConfirmation', 'dontAddToRecent'],
    });
    if (selected.canceled || !selected.filePath) return { completed: false, message: '已取消导出' };
    const handle = await core.domains.memory('memory.export.prepare', input);
    try {
      await writeVaultZip(core.domains, handle, selected.filePath).catch((error: unknown) => {
        throw exportNotWritten(error);
      });
      return { completed: true, message: 'Vault 已完整导出为 ZIP' };
    } finally {
      try {
        await core.domains.memory('memory.export.close', { export_id: handle.export_id });
      } catch {
        /* Snapshot expires automatically; an export already saved must not be reported as undone. */
      }
    }
  }
  return core.domains.memory(
    command as MemoryCoreCommand,
    params as MemoryCoreParams[MemoryCoreCommand],
  );
}
