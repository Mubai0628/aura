import {
  Notification,
  ipcMain,
  nativeImage,
  type BrowserWindow,
  type IpcMainInvokeEvent,
} from 'electron';
import type { AgentSessionsActivity } from '@aura/contracts/generated';

import type { AppUpdateState } from '../../shared/app-updates.js';
import {
  NOTIFICATION_FOREGROUND_CHANNEL,
  NOTIFICATION_IN_APP_CHANNEL,
  NOTIFICATION_OPEN_CHANNEL,
  NOTIFICATION_PREFERENCES_CHANNEL,
  NOTIFICATION_UNSEEN_CHANNEL,
  NOTIFICATION_UNSEEN_DETAILS_CHANNEL,
  UPDATES_IN_FRONT,
  isNotificationPreferencesCommand,
  type InAppSessionNotice,
  type NotificationPreferences,
  type NotificationTarget,
  type UnseenNoticeKind,
  type UnseenSessionNotice,
} from '../../shared/notifications.js';
import { publishToRenderer } from '../publish-to-renderer.js';
import { AttentionBadge, BADGE_SIZE, badgePixels, type BadgeTone } from './attention-badge.js';
import { NotificationPreferencesStore } from './preferences.js';
import { SessionNotifier, type SessionNoticeKind } from './session-notifier.js';
import { announceUpdate } from './update-notice.js';

/** How often the conversations are looked at for what they need. */
const POLL_EVERY_MS = 1_500;

function highestBadgeTone(entries: readonly UnseenSessionNotice[]): BadgeTone {
  if (
    entries.some(
      (entry) => entry.kind === 'approval' || entry.kind === 'question' || entry.kind === 'input',
    )
  ) {
    return 'warning';
  }
  if (entries.some((entry) => entry.kind === 'failed')) {
    return 'danger';
  }
  return 'completed';
}

function isWaitingNoticeKind(kind: UnseenNoticeKind | undefined): boolean {
  return kind === 'approval' || kind === 'question' || kind === 'input';
}

function noticeAllowed(kind: UnseenNoticeKind, preferences: NotificationPreferences): boolean {
  switch (kind) {
    case 'approval':
      return preferences.approvals;
    case 'question':
    case 'input':
      return preferences.questions;
    case 'completed':
      return preferences.completions;
    case 'failed':
      return preferences.failures;
    case 'updates':
      return preferences.updates;
  }
}

const SESSION_TEXT: Record<SessionNoticeKind, { title: string; body: string }> = {
  approval: { title: '需要审批', body: '有操作等你批准' },
  question: { title: '等待你的回答', body: '模型在等你回答或决定' },
  input: { title: '需要你输入', body: '终端在等你输入' },
  completed: { title: '任务完成', body: '任务已完成' },
  failed: { title: '任务没有完成', body: '出错或暂停了，需要你看一下' },
};

export interface RegisteredNotifications {
  /** Aura's update state as it changes: a new version is announced once. */
  updateState(state: AppUpdateState): void;
  stop(): void;
}

/**
 * Windows notifications: a new version of Aura, and what a conversation the user is not looking
 * at needs or has done. A conversation is in front while Aura's window has focus and shows it.
 * Clicking a notification brings the window forward with what it was about. A conversation's
 * notification also puts a red dot on Aura's taskbar button, and flashes it while the window is
 * in the background, until that conversation has been in front.
 */
export function registerNotifications(options: {
  dataRoot: string;
  /** Aura's icon, shown on its notifications; none in a development run. */
  icon?: string;
  window: () => BrowserWindow | undefined;
  trust: (event: IpcMainInvokeEvent) => void;
  /** Core's activity read; fails while Core is not running. */
  readActivity: (request: { ended_turns: string[] }) => Promise<AgentSessionsActivity>;
  sessionTitle: (sessionId: string) => string | undefined;
  log: (event: string, fields: Record<string, unknown>) => void;
}): RegisteredNotifications {
  const store = new NotificationPreferencesStore(options.dataRoot);
  let foreground: string | null = null;
  const live = () => {
    const window = options.window();
    return window === undefined || window.isDestroyed() ? undefined : window;
  };
  const inFront = (sessionId: string) => {
    const window = live();
    return (
      window !== undefined &&
      window.isFocused() &&
      !window.isMinimized() &&
      foreground === sessionId
    );
  };
  const icons: Record<BadgeTone, Electron.NativeImage> = {
    warning: nativeImage.createFromBitmap(badgePixels('warning'), {
      width: BADGE_SIZE,
      height: BADGE_SIZE,
    }),
    danger: nativeImage.createFromBitmap(badgePixels('danger'), {
      width: BADGE_SIZE,
      height: BADGE_SIZE,
    }),
    completed: nativeImage.createFromBitmap(badgePixels('completed'), {
      width: BADGE_SIZE,
      height: BADGE_SIZE,
    }),
  };
  const badge = new AttentionBadge({
    inFront,
    apply: (unseen, entries) => {
      const window = live();
      if (window === undefined) return;
      const count = unseen.length;
      const tone = highestBadgeTone(entries);
      window.setOverlayIcon(
        count > 0 ? icons[tone] : null,
        count > 0 ? `${count} 项需要你查看` : '',
      );
      if (count === 0) window.flashFrame(false);
      publishToRenderer(window.webContents, NOTIFICATION_UNSEEN_CHANNEL, unseen);
      publishToRenderer(window.webContents, NOTIFICATION_UNSEEN_DETAILS_CHANNEL, entries);
    },
  });
  interface ShownNotificationMeta {
    sessionId?: string;
    kind?: UnseenNoticeKind;
  }
  // A shown notification is kept until clicked, closed, superseded, or cleared.
  const shown = new Map<Notification, ShownNotificationMeta>();
  const closeShown = (predicate: (meta: ShownNotificationMeta) => boolean) => {
    for (const [notification, meta] of [...shown.entries()]) {
      if (!predicate(meta)) continue;
      shown.delete(notification);
      notification.close();
    }
  };
  // The window a focus listener was added to: the dot goes and the flashing stops on focus.
  const watched = new WeakSet<BrowserWindow>();
  const watch = () => {
    const window = live();
    if (window === undefined || watched.has(window)) return;
    watched.add(window);
    window.on('focus', () => {
      window.flashFrame(false);
      badge.look();
      closeShown((meta) => meta.sessionId !== undefined && inFront(meta.sessionId));
    });
  };

  const open = (target: NotificationTarget) => {
    const window = options.window();
    if (window === undefined || window.isDestroyed()) return;
    if (window.isMinimized()) window.restore();
    window.show();
    window.focus();
    publishToRenderer(window.webContents, NOTIFICATION_OPEN_CHANNEL, target);
  };
  const show = (
    title: string,
    body: string,
    target: NotificationTarget,
    meta: ShownNotificationMeta = {},
  ) => {
    if (!Notification.isSupported()) return;
    const notification = new Notification({
      title,
      body,
      ...(options.icon ? { icon: options.icon } : {}),
    });
    shown.set(notification, meta);
    notification.on('click', () => {
      shown.delete(notification);
      open(target);
    });
    notification.on('close', () => shown.delete(notification));
    notification.show();
  };
  // The red dot until `key` has been in front, and a flash while Aura is in the background.
  const attention = (key: string, kind: UnseenNoticeKind = 'completed') => {
    watch();
    badge.add(key, kind);
    const window = live();
    if (window !== undefined && !window.isFocused()) window.flashFrame(true);
  };

  ipcMain.handle(NOTIFICATION_PREFERENCES_CHANNEL, async (event, value: unknown) => {
    options.trust(event);
    if (!isNotificationPreferencesCommand(value)) throw new Error('notifications.invalid_command');
    if (value.kind === 'get') return store.read();
    const saved = await store.save(value.preferences);
    badge.clearMatching((_sessionId, kind) => !noticeAllowed(kind, saved));
    closeShown((meta) => meta.kind !== undefined && !noticeAllowed(meta.kind, saved));
    return saved;
  });
  ipcMain.handle(NOTIFICATION_UNSEEN_CHANNEL, (event) => {
    options.trust(event);
    return badge.unseen;
  });
  ipcMain.handle(NOTIFICATION_UNSEEN_DETAILS_CHANNEL, (event) => {
    options.trust(event);
    return badge.entries;
  });
  ipcMain.handle(NOTIFICATION_FOREGROUND_CHANNEL, (event, value: unknown) => {
    options.trust(event);
    foreground = typeof value === 'string' ? value : null;
    badge.look();
    closeShown((meta) => meta.sessionId !== undefined && inFront(meta.sessionId));
  });

  const notifier = new SessionNotifier({
    read: options.readActivity,
    preferences: () => store.current,
    inFront,
    onWaitingCleared: (sessionId) => {
      badge.clearMatching((id, kind) => id === sessionId && isWaitingNoticeKind(kind));
      closeShown((meta) => meta.sessionId === sessionId && isWaitingNoticeKind(meta.kind));
    },
    notify: ({ sessionId, kind }) => {
      const title = options.sessionTitle(sessionId);
      const text = SESSION_TEXT[kind];
      const body = title ? `「${title}」${text.body}` : text.body;
      closeShown((meta) => meta.sessionId === sessionId);
      // Update unseen details before publishing the in-app notice so the renderer
      // sees the matching state when reconciling open banners.
      attention(sessionId, kind);
      const window = live();
      const windowFocused = window !== undefined && window.isFocused() && !window.isMinimized();
      if (windowFocused) {
        const payload: InAppSessionNotice = { sessionId, kind, title: text.title, body };
        publishToRenderer(window.webContents, NOTIFICATION_IN_APP_CHANNEL, payload);
      } else {
        show(text.title, body, { kind: 'session', sessionId }, { sessionId, kind });
      }
    },
  });
  let polling = false;
  let failing = false;
  const timer = setInterval(() => {
    badge.look();
    const switches = store.current;
    if (
      polling ||
      !(switches.approvals || switches.questions || switches.completions || switches.failures)
    )
      return;
    polling = true;
    notifier
      .poll()
      .then(() => {
        failing = false;
      })
      .catch((error: unknown) => {
        // Core is starting or restarting; the next look tries again. Said once per stretch.
        if (!failing)
          options.log('notifications.activity_unavailable', {
            message: error instanceof Error ? error.message : String(error),
          });
        failing = true;
      })
      .finally(() => {
        polling = false;
      });
  }, POLL_EVERY_MS);

  return {
    updateState(state) {
      void announceUpdate(state, {
        allowed: async () => (await store.read()).updates,
        announced: () => store.announcedUpdate,
        remember: (version) => store.announced(version),
        inFront,
        show: (title, body) => {
          closeShown((meta) => meta.kind === 'updates');
          show(title, body, { kind: 'updates' }, { sessionId: UPDATES_IN_FRONT, kind: 'updates' });
        },
        attention: (key) => attention(key, 'updates'),
      });
    },
    stop() {
      clearInterval(timer);
    },
  };
}
