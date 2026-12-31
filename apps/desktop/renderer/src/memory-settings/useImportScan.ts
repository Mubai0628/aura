import { useEffect, useRef, type Dispatch, type SetStateAction } from 'react';
import type {
  MemoryImportSnapshot,
  MemoryImportView,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import type { useMemory } from './useMemory';

type Update<T> = Dispatch<SetStateAction<T>>;

function mergePage(previous: MemoryImportView | null, next: MemoryImportView) {
  if (previous?.task_id !== next.task_id || next.phase === 'cancelled') return next;
  const entries = previous.entries.slice();
  for (const entry of next.entries) {
    if (entry.index <= entries.length) entries[entry.index] = entry;
  }
  return { ...next, entries, next_after: entries.length < next.total ? entries.length : null };
}

/** Scan requests have a separate lifetime from committed writer batches. Only the
 * current task may extend the visible rows. Closing the dialog leaves a resumable scan. */
export function useImportScan(
  call: ReturnType<typeof useMemory>['call'],
  vault: MemoryVaultRequest,
  id: MemoryImportView['task_id'] | undefined,
  setTask: Update<MemoryImportView | null>,
  setOverrides: Update<Map<number, boolean>>,
  failed: (cause: unknown) => string,
  setError: Update<string>,
) {
  const active = useRef<AbortController | undefined>(undefined);
  useEffect(() => {
    if (!id) return;
    const controller = new AbortController();
    active.current = controller;
    const scan = async () => {
      let cursor = 0;
      while (!controller.signal.aborted) {
        const { task }: MemoryImportSnapshot = await call('memory.import.advance', {
          vault,
          task_id: id,
          scan_after: cursor,
        });
        if (controller.signal.aborted) return;
        if (!task) throw new Error('找不到导入任务，请重新选择文件。');
        if (task.task_id !== id || (task.phase !== 'scanning' && task.phase !== 'preview')) {
          setTask(task);
          return;
        }
        const checked = task.phase === 'preview' ? task.total : (task.checked ?? 0);
        const reconsider = task.entries.filter(
          (entry) => entry.index < checked && (entry.review || entry.issue),
        );
        if (reconsider.length) {
          setOverrides((previous) => {
            const update = new Map(previous);
            for (const entry of reconsider) update.delete(entry.index);
            return update;
          });
        }
        setTask((previous) => mergePage(previous, task));
        if (task.phase === 'preview') return;
        // If a second window already scanned ahead, read only the next contiguous page.
        cursor = Math.min(checked, cursor + task.entries.length);
      }
    };
    void scan().catch((cause: unknown) => {
      if (!controller.signal.aborted) setError(failed(cause));
    });
    return () => controller.abort();
  }, [call, vault, id, setTask, setOverrides, failed, setError]);

  return () => active.current?.abort();
}
