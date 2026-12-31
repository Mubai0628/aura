import type {
  CheckpointItem,
  CheckpointPolicy,
  CheckpointReport,
  CheckpointCommand,
  CheckpointQuery,
} from '@aura/contracts/generated';
import { storage } from './bridge';

export type StoredTask = Extract<CheckpointItem, { kind: 'task' }>;
export const MIB = 1024 * 1024;
export const top = { view: { scope: 'projects' }, offset: 0 } as const;

export function amount(bytes: number): string {
  if (!bytes) return '0 B';
  if (bytes < 1024) return bytes + ' B';
  const n = bytes >= 1024 * MIB ? 3 : bytes >= MIB ? 2 : 1;
  const value = bytes / 1024 ** n;
  return (
    Number(value.toFixed(value >= 100 ? 0 : value >= 10 ? 1 : 2)) +
    ' ' +
    ['B', 'KiB', 'MiB', 'GiB'][n]
  );
}

export const samePolicy = (a: CheckpointPolicy, b: CheckpointPolicy) =>
  a.soft_limit_mib === b.soft_limit_mib &&
  a.hard_limit_mib === b.hard_limit_mib &&
  a.recent_tasks === b.recent_tasks &&
  a.retention_days === b.retention_days;

export const collectable = (r: CheckpointReport) =>
  r.usage.reclaimable_tasks + ' 个任务，约 ' + amount(r.usage.reclaimable_bytes);

export async function loadCheckpoints(query: CheckpointQuery) {
  const result = await storage()?.checkpoints(query);
  if (!result?.ok) throw new Error('checkpoint.read');
  return result.value;
}

export async function applyCheckpoints(command: CheckpointCommand) {
  const result = await storage()?.updateCheckpoints(command);
  if (!result?.ok) throw new Error('checkpoint.update');
  return result.value;
}

export function taskTitle(task: StoredTask) {
  const at = new Date(task.updated_at_ms);
  return at.toLocaleString('zh-CN', {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  });
}
