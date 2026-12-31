import { dialog, type BrowserWindow, type OpenDialogOptions } from 'electron';
import type { MemoryImportKind, MemoryImportMode } from '@aura/contracts/generated';

const picking = new WeakSet<BrowserWindow>();

export async function chooseMemoryImportSources(
  owner: BrowserWindow,
  kind: MemoryImportKind,
  mode: MemoryImportMode = 'aura_native',
): Promise<[string, ...string[]] | null> {
  if (picking.has(owner)) throw new Error('导入选择框已打开。请先完成选择，再打开新的选择框。');
  picking.add(owner);
  const filters =
    mode === 'other_agent'
      ? [
          {
            name: '记忆与文档文件',
            extensions: ['md', 'markdown', 'txt', 'json', 'jsonl', 'yaml', 'yml'],
          },
        ]
      : [{ name: 'Markdown 和文本', extensions: ['md', 'markdown', 'txt'] }];
  const options: OpenDialogOptions =
    kind === 'folder'
      ? { title: '选择记忆文件夹', properties: ['openDirectory', 'dontAddToRecent'] }
      : {
          title: '选择记忆文件',
          properties: ['openFile', 'multiSelections', 'dontAddToRecent'],
          filters,
        };
  try {
    const selected = await dialog.showOpenDialog(owner, options);
    const [first, ...rest] = selected.filePaths;
    return selected.canceled || owner.isDestroyed() || first === undefined
      ? null
      : [first, ...rest];
  } finally {
    picking.delete(owner);
  }
}
