import { randomUUID } from 'node:crypto';
import { lstatSync, readFileSync } from 'node:fs';
import { mkdir, open, rename, rm } from 'node:fs/promises';
import { join } from 'node:path';
import type { App } from 'electron';
import type { UiSettingsSnapshot } from '@aura/contracts/generated';

const FILE = 'ui-gpu-preference.v1.json';

type Startup = Pick<App, 'whenReady'> & {
  commandLine: Pick<App['commandLine'], 'appendSwitch'>;
};
type Log = (event: string, fields: Record<string, unknown>) => Promise<void>;

export function startUiGpuPreference(app: Startup, dataRoot: string, log: Log) {
  const path = join(dataRoot, FILE);
  let saved = readPreference(path);
  let revision: number | undefined;
  let pending = Promise.resolve();
  if (saved ?? true) app.commandLine.appendSwitch('force_high_performance_gpu');
  const ready = app.whenReady();

  return {
    ready,
    observe(snapshot: UiSettingsSnapshot): Promise<void> {
      const nextRevision = snapshot.revision ?? undefined;
      // A get can answer after an update whose value has already been received.
      if (nextRevision !== undefined && revision !== undefined && nextRevision < revision) {
        return pending;
      }
      revision = nextRevision;
      const enabled = snapshot.settings.high_frame_rate ?? true;
      pending = pending.then(async () => {
        if (saved === enabled) return;
        try {
          await writePreference(dataRoot, path, enabled);
          saved = enabled;
        } catch (error) {
          const code = error instanceof Error && 'code' in error ? error.code : undefined;
          await log('ui_gpu_preference.write_failed', { code }).catch(() => undefined);
        }
      });
      return pending;
    },
  };
}

function readPreference(path: string): boolean | undefined {
  try {
    const file = lstatSync(path);
    if (!file.isFile() || file.size > 256) return undefined;
    const value: unknown = JSON.parse(readFileSync(path, 'utf8'));
    if (
      typeof value === 'object' &&
      value !== null &&
      Object.keys(value).length === 2 &&
      'schema_version' in value &&
      value.schema_version === 1 &&
      'high_frame_rate' in value &&
      typeof value.high_frame_rate === 'boolean'
    ) {
      return value.high_frame_rate;
    }
  } catch {
    // The mirror can be reconstructed from Core after startup.
  }
  return undefined;
}

async function writePreference(root: string, path: string, enabled: boolean): Promise<void> {
  await mkdir(root, { recursive: true });
  const temporary = `${path}.${randomUUID()}.tmp`;
  const file = await open(temporary, 'wx');
  try {
    try {
      await file.writeFile(JSON.stringify({ schema_version: 1, high_frame_rate: enabled }) + '\n');
      await file.sync();
    } finally {
      await file.close();
    }
    await rename(temporary, path);
  } finally {
    await rm(temporary, { force: true }).catch(() => undefined);
  }
}
