import type { UiSettings, UiSettingsSnapshot } from '@aura/contracts/generated';
import { useEffect, useSyncExternalStore } from 'react';
import { userMessage } from './agent-session/user-message';
import { refusedAction } from './agent-session/failure-text';
import { setHighFrameRate } from './motion/frame-rate';

/** The interface settings were not read: why, and what cannot be changed until they are. */
const unread = (error: unknown): string =>
  refusedAction(error, '界面设置没有读到', '终端、主题和调试选项暂时不能改；请点“重试”。');

/**
 * 设置 → 通用: the interface settings Core keeps — whether the session shows its debugging
 * information and which terminal a terminal tab opens. One store serves the window; what it shows
 * before Core answers, or when it cannot, is the defaults.
 */
export const DEFAULT_UI_SETTINGS: UiSettings = {
  show_debug_information: false,
  default_terminal: 'power_shell',
};

export interface UiSettingsState {
  loading: boolean;
  saving: boolean;
  snapshot?: UiSettingsSnapshot | undefined;
  error?: string | undefined;
}

class UiSettingsStore {
  readonly #listeners = new Set<() => void>();
  #state: UiSettingsState = { loading: true, saving: false };
  #readers = 0;
  #saving = false;
  /** Each read and save is numbered; an older answer never replaces a newer one. */
  #generation = 0;

  getSnapshot = (): UiSettingsState => this.#state;

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  start(): void {
    this.#readers += 1;
    if (this.#readers === 1 || this.#state.error !== undefined) void this.reload();
  }

  stop(): void {
    this.#readers = Math.max(0, this.#readers - 1);
  }

  reload = async (): Promise<void> => {
    const generation = ++this.#generation;
    try {
      const result = await window.aura.v1.getUiSettings();
      if (generation !== this.#generation) return;
      this.#set(
        result.ok
          ? { loading: false, saving: this.#saving, snapshot: result.value }
          : {
              loading: false,
              saving: this.#saving,
              snapshot: this.#state.snapshot,
              error: unread(result.error),
            },
      );
    } catch (reason) {
      if (generation !== this.#generation) return;
      this.#set({
        loading: false,
        saving: this.#saving,
        snapshot: this.#state.snapshot,
        error: unread(reason),
      });
    }
  };

  /** Saves at the revision shown; answers the reason it was not saved, if it was not. */
  save = async (settings: UiSettings): Promise<string | undefined> => {
    if (this.#saving) return undefined;
    const revision = this.#state.snapshot?.revision;
    if (revision == null) return '界面设置尚未读取，请稍后再改。';
    this.#saving = true;
    this.#set({ ...this.#state, saving: true });
    const generation = ++this.#generation;
    try {
      const result = await window.aura.v1.updateUiSettings({
        expected_revision: revision,
        settings,
      });
      if (result.ok) {
        if (generation === this.#generation) {
          this.#set({ loading: false, saving: false, snapshot: result.value });
        } else {
          this.#set({ ...this.#state, saving: false });
        }
        return undefined;
      }
      this.#set({ ...this.#state, saving: false });
      void this.reload();
      return userMessage(result.error, '设置没有保存，请重试。');
    } catch (reason) {
      this.#set({ ...this.#state, saving: false });
      void this.reload();
      return userMessage(reason, '设置没有保存，请重试。');
    } finally {
      this.#saving = false;
      if (this.#state.saving) this.#set({ ...this.#state, saving: false });
    }
  };

  resetForTests(): void {
    this.#readers = 0;
    this.#saving = false;
    this.#generation += 1;
    this.#state = { loading: true, saving: false };
  }

  #set(state: UiSettingsState): void {
    this.#state = state;
    if (state.snapshot) {
      const settings: UiSettings = state.snapshot.settings;
      setHighFrameRate(settings.high_frame_rate ?? true);
    }
    for (const listener of this.#listeners) listener();
  }
}

const store = new UiSettingsStore();

export function useUiSettings() {
  useEffect(() => {
    store.start();
    return () => store.stop();
  }, []);
  const state = useSyncExternalStore(store.subscribe, store.getSnapshot);
  return {
    ...state,
    settings: (state.snapshot?.settings ?? DEFAULT_UI_SETTINGS) as UiSettings,
    save: store.save,
    reload: store.reload,
  };
}

export function resetUiSettingsForTests(): void {
  store.resetForTests();
}
