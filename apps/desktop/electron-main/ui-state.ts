import { mkdir, readFile, rename, unlink, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { ipcMain, type IpcMainInvokeEvent } from 'electron';

import {
  DESKTOP_UI_STATE_CHANNEL,
  MAX_PERSISTED_SESSIONS,
  MAX_PERSISTED_TURNS_PER_SESSION,
  isDesktopUiStateCommand,
  isEmptyTurnDisclosure,
  readDesktopUiState,
  readTurnDisclosure,
  type DesktopUiStateV1,
  type PersistedTurnDisclosureV1,
} from '../shared/ui-state.js';

function cloneState(state: DesktopUiStateV1): DesktopUiStateV1 {
  return readDesktopUiState(state);
}

/**
 * Atomic file-backed desktop UI state store (`<dataRoot>/desktop/ui-state.v1.json`).
 * Persists sidebar workspace expansion and recent initial-load turn disclosures across
 * restarts and upgrades without affecting Core-owned data.
 */
export class DesktopUiStateStore {
  readonly #path: string;
  #saved: DesktopUiStateV1 = { expandedWorkspaces: null, recentTurnDisclosures: {} };
  #loaded: Promise<void>;
  #writes: Promise<void> = Promise.resolve();

  constructor(namespaceDataRoot: string) {
    this.#path = resolve(namespaceDataRoot, 'desktop/ui-state.v1.json');
    this.#loaded = this.#load();
  }

  async read(): Promise<DesktopUiStateV1> {
    await this.#loaded;
    return cloneState(this.#saved);
  }

  async setExpandedWorkspaces(workspaceIds: readonly string[]): Promise<DesktopUiStateV1> {
    await this.#loaded;
    const normalized = readDesktopUiState({ expandedWorkspaces: [...workspaceIds] });
    const nextIds = normalized.expandedWorkspaces ?? [];
    const prevIds = this.#saved.expandedWorkspaces;
    if (
      prevIds !== null &&
      prevIds.length === nextIds.length &&
      prevIds.every((id, index) => id === nextIds[index])
    ) {
      return cloneState(this.#saved);
    }
    this.#saved = { ...this.#saved, expandedWorkspaces: nextIds };
    await this.#enqueueWrite();
    return cloneState(this.#saved);
  }

  async setTurnDisclosure(
    sessionId: string,
    turnTaskId: string,
    rawDisclosure: PersistedTurnDisclosureV1,
  ): Promise<DesktopUiStateV1> {
    await this.#loaded;
    const disclosure = readTurnDisclosure(rawDisclosure);
    const nextSessions: Record<string, Record<string, PersistedTurnDisclosureV1>> = {
      ...this.#saved.recentTurnDisclosures,
    };
    const existingTurns = { ...(nextSessions[sessionId] ?? {}) };
    if (isEmptyTurnDisclosure(disclosure)) {
      if (!(turnTaskId in existingTurns)) {
        return cloneState(this.#saved);
      }
      delete existingTurns[turnTaskId];
    } else {
      // Refresh insertion order so eviction drops the oldest sessions/turns first.
      delete existingTurns[turnTaskId];
      existingTurns[turnTaskId] = disclosure;
      const turnKeys = Object.keys(existingTurns);
      while (turnKeys.length > MAX_PERSISTED_TURNS_PER_SESSION) {
        const oldest = turnKeys.shift();
        if (oldest !== undefined) delete existingTurns[oldest];
      }
    }
    delete nextSessions[sessionId];
    if (Object.keys(existingTurns).length > 0) {
      nextSessions[sessionId] = existingTurns;
      const sessionKeys = Object.keys(nextSessions);
      while (sessionKeys.length > MAX_PERSISTED_SESSIONS) {
        const oldest = sessionKeys.shift();
        if (oldest !== undefined) delete nextSessions[oldest];
      }
    }
    this.#saved = { ...this.#saved, recentTurnDisclosures: nextSessions };
    await this.#enqueueWrite();
    return cloneState(this.#saved);
  }

  async pruneSessionTurns(
    sessionId: string,
    keepTurnTaskIds: readonly string[],
  ): Promise<DesktopUiStateV1> {
    await this.#loaded;
    const existingTurns = this.#saved.recentTurnDisclosures[sessionId];
    if (!existingTurns) return cloneState(this.#saved);
    const keep = new Set(keepTurnTaskIds);
    const nextTurns: Record<string, PersistedTurnDisclosureV1> = {};
    let removed = false;
    for (const [turnId, disclosure] of Object.entries(existingTurns)) {
      if (keep.has(turnId)) nextTurns[turnId] = disclosure;
      else removed = true;
    }
    if (!removed) return cloneState(this.#saved);
    const nextSessions = { ...this.#saved.recentTurnDisclosures };
    if (Object.keys(nextTurns).length > 0) nextSessions[sessionId] = nextTurns;
    else delete nextSessions[sessionId];
    this.#saved = { ...this.#saved, recentTurnDisclosures: nextSessions };
    await this.#enqueueWrite();
    return cloneState(this.#saved);
  }

  async flush(): Promise<void> {
    await this.#loaded;
    await this.#writes.catch(() => undefined);
  }

  async #load(): Promise<void> {
    try {
      const raw = await readFile(this.#path, 'utf8');
      this.#saved = readDesktopUiState(JSON.parse(raw));
    } catch {
      this.#saved = { expandedWorkspaces: null, recentTurnDisclosures: {} };
    }
  }

  #enqueueWrite(): Promise<void> {
    const snapshot = cloneState(this.#saved);
    const task = this.#writes
      .catch(() => undefined)
      .then(async () => {
        await mkdir(dirname(this.#path), { recursive: true });
        const temporary = `${this.#path}.${process.pid}.tmp`;
        try {
          await writeFile(
            temporary,
            JSON.stringify({
              schema_version: 1,
              expandedWorkspaces: snapshot.expandedWorkspaces,
              recentTurnDisclosures: snapshot.recentTurnDisclosures,
            }),
            'utf8',
          );
          await rename(temporary, this.#path);
        } catch (error) {
          await unlink(temporary).catch(() => undefined);
          throw error;
        }
      });
    this.#writes = task;
    return task;
  }
}

export interface RegisteredDesktopUiState {
  store: DesktopUiStateStore;
  flush(): Promise<void>;
}

export function registerDesktopUiState(options: {
  dataRoot: string;
  trust: (event: IpcMainInvokeEvent) => void;
}): RegisteredDesktopUiState {
  const store = new DesktopUiStateStore(options.dataRoot);
  ipcMain.handle(DESKTOP_UI_STATE_CHANNEL, async (event, command: unknown) => {
    options.trust(event);
    if (!isDesktopUiStateCommand(command)) throw new Error('ui_state.invalid_command');
    if (command.kind === 'get') return store.read();
    if (command.kind === 'set-expanded-workspaces') {
      return store.setExpandedWorkspaces(command.workspaceIds);
    }
    if (command.kind === 'set-turn-disclosure') {
      return store.setTurnDisclosure(command.sessionId, command.turnTaskId, command.disclosure);
    }
    return store.pruneSessionTurns(command.sessionId, command.keepTurnTaskIds);
  });
  return {
    store,
    flush: () => store.flush(),
  };
}
