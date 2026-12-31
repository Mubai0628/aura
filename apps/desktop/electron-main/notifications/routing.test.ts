// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentSessionsActivity } from '@aura/contracts/generated';

import {
  NOTIFICATION_FOREGROUND_CHANNEL,
  NOTIFICATION_IN_APP_CHANNEL,
  NOTIFICATION_PREFERENCES_CHANNEL,
  NOTIFICATION_UNSEEN_CHANNEL,
  NOTIFICATION_UNSEEN_DETAILS_CHANNEL,
  DEFAULT_NOTIFICATION_PREFERENCES,
  type NotificationPreferences,
} from '../../shared/notifications.js';

const handlers = new Map<string, (event: unknown, value?: unknown) => unknown>();
const osShown: Array<{ title: string; body: string; close: ReturnType<typeof vi.fn> }> = [];
const sent = new Map<string, unknown[]>();
const setOverlayIcon = vi.fn();
const flashFrame = vi.fn();
let currentPrefs: NotificationPreferences = { ...DEFAULT_NOTIFICATION_PREFERENCES };

vi.mock('electron', () => {
  class MockNotification {
    static isSupported = () => true;
    #title: string;
    #body: string;
    close = vi.fn();
    constructor(options: { title: string; body: string }) {
      this.#title = options.title;
      this.#body = options.body;
    }
    on = vi.fn();
    show = () => {
      osShown.push({ title: this.#title, body: this.#body, close: this.close });
    };
  }
  return {
    Notification: MockNotification,
    ipcMain: {
      handle: (channel: string, listener: (event: unknown, value?: unknown) => unknown) => {
        handlers.set(channel, listener);
      },
    },
    nativeImage: {
      createFromBitmap: () => ({}),
    },
  };
});

vi.mock('./preferences.js', () => ({
  NotificationPreferencesStore: class {
    get current() {
      return currentPrefs;
    }
    async read() {
      return currentPrefs;
    }
    async save(next: NotificationPreferences) {
      currentPrefs = { ...next };
      return currentPrefs;
    }
    get announcedUpdate() {
      return null;
    }
    async announced() {}
  },
}));

import { registerNotifications } from './index.js';

const A = 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAA';
const B = 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAB';
const T1 = 'trn_01ARZ3NDEKTSV4RRFFQ69G5FA1';

describe('notification routing across window focus states', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    handlers.clear();
    osShown.length = 0;
    sent.clear();
    setOverlayIcon.mockReset();
    flashFrame.mockReset();
    currentPrefs = { ...DEFAULT_NOTIFICATION_PREFERENCES };
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function setup(focused: boolean) {
    let state = { focused, minimized: false };
    let nextActivity: AgentSessionsActivity = {
      sessions: [{ session_id: B, state: 'running', turn_task_ids: [T1] }],
    };
    const window = {
      isDestroyed: () => false,
      isFocused: () => state.focused,
      isMinimized: () => state.minimized,
      setOverlayIcon,
      flashFrame,
      on: vi.fn(),
      show: vi.fn(),
      restore: vi.fn(),
      focus: vi.fn(),
      webContents: {
        isDestroyed: () => false,
        send: (channel: string, payload: unknown) => {
          const list = sent.get(channel) ?? [];
          list.push(payload);
          sent.set(channel, list);
        },
      },
    };
    const registered = registerNotifications({
      dataRoot: 'C:\\synthetic-data',
      window: () => window as never,
      trust: () => undefined,
      readActivity: async () => nextActivity,
      sessionTitle: (id) => (id === B ? '后台任务' : '当前会话'),
      log: () => undefined,
    });
    return {
      registered,
      setState: (next: { focused: boolean; minimized: boolean }) => {
        state = next;
      },
      setActivity: (next: AgentSessionsActivity) => {
        nextActivity = next;
      },
    };
  }

  it('sends in-app notice without OS toast or flash when focused on another session', async () => {
    const h = setup(true);
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, A);
    await vi.advanceTimersByTimeAsync(1_500);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'question', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);

    expect(osShown).toEqual([]);
    expect(flashFrame).not.toHaveBeenCalled();
    expect(sent.get(NOTIFICATION_IN_APP_CHANNEL)).toEqual([
      {
        sessionId: B,
        kind: 'question',
        title: '等待你的回答',
        body: '「后台任务」模型在等你回答或决定',
      },
    ]);
    expect(sent.get(NOTIFICATION_UNSEEN_CHANNEL)?.at(-1)).toEqual([B]);
    expect(sent.get(NOTIFICATION_UNSEEN_DETAILS_CHANNEL)?.at(-1)).toEqual([
      { sessionId: B, kind: 'question' },
    ]);

    // Turning off questions clears the unseen question notice.
    await handlers.get(NOTIFICATION_PREFERENCES_CHANNEL)!(
      {},
      {
        kind: 'set',
        preferences: { ...DEFAULT_NOTIFICATION_PREFERENCES, questions: false },
      },
    );
    expect(sent.get(NOTIFICATION_UNSEEN_DETAILS_CHANNEL)?.at(-1)).toEqual([]);
    h.registered.stop();
  });

  it('sends OS toast and flashes taskbar when Aura is not focused', async () => {
    const h = setup(false);
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, A);
    await vi.advanceTimersByTimeAsync(1_500);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'approval', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);

    expect(sent.get(NOTIFICATION_IN_APP_CHANNEL)).toBeUndefined();
    expect(osShown.map(({ title, body }) => ({ title, body }))).toEqual([
      { title: '需要审批', body: '「后台任务」有操作等你批准' },
    ]);
    expect(flashFrame).toHaveBeenCalledWith(true);
    expect(setOverlayIcon).toHaveBeenCalled();
    h.registered.stop();
  });

  it('closes stale OS approval notification and clears badge/flash when waiting clears', async () => {
    const h = setup(false);
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, A);
    await vi.advanceTimersByTimeAsync(1_500);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'approval', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);

    expect(osShown).toHaveLength(1);
    expect(flashFrame).toHaveBeenCalledWith(true);

    h.setActivity({
      sessions: [{ session_id: B, state: 'running', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);

    expect(osShown[0]!.close).toHaveBeenCalledTimes(1);
    expect(sent.get(NOTIFICATION_UNSEEN_DETAILS_CHANNEL)?.at(-1)).toEqual([]);
    expect(setOverlayIcon).toHaveBeenLastCalledWith(null, '');
    expect(flashFrame).toHaveBeenLastCalledWith(false);
    h.registered.stop();
  });

  it('closes prior OS notification when a newer notice supersedes it for the same session', async () => {
    const h = setup(false);
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, A);
    await vi.advanceTimersByTimeAsync(1_500);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'approval', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);
    expect(osShown).toHaveLength(1);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'question', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);
    expect(osShown).toHaveLength(2);
    expect(osShown[0]!.close).toHaveBeenCalledTimes(1);
    expect(osShown[1]!.close).not.toHaveBeenCalled();
    h.registered.stop();
  });

  it('closes open OS notifications when disabled by preferences or viewed in foreground', async () => {
    const h = setup(false);
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, A);
    await vi.advanceTimersByTimeAsync(1_500);

    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'approval', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);
    expect(osShown).toHaveLength(1);

    await handlers.get(NOTIFICATION_PREFERENCES_CHANNEL)!(
      {},
      {
        kind: 'set',
        preferences: { ...DEFAULT_NOTIFICATION_PREFERENCES, approvals: false },
      },
    );
    expect(osShown[0]!.close).toHaveBeenCalledTimes(1);

    await handlers.get(NOTIFICATION_PREFERENCES_CHANNEL)!(
      {},
      {
        kind: 'set',
        preferences: { ...DEFAULT_NOTIFICATION_PREFERENCES, approvals: true },
      },
    );
    h.setActivity({
      sessions: [{ session_id: B, state: 'waiting', waiting_for: 'question', turn_task_ids: [T1] }],
    });
    await vi.advanceTimersByTimeAsync(1_500);
    expect(osShown).toHaveLength(2);

    h.setState({ focused: true, minimized: false });
    handlers.get(NOTIFICATION_FOREGROUND_CHANNEL)!({}, B);
    expect(osShown[1]!.close).toHaveBeenCalledTimes(1);
    h.registered.stop();
  });
});
