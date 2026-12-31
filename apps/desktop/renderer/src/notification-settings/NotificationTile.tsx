import { useEffect, useRef, useState } from 'react';

import type { NotificationPreferences } from '../../../shared/notifications';
import { SwitchRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { userMessage } from '../agent-session/user-message';

const SWITCHES: readonly (readonly [
  kind: keyof NotificationPreferences,
  name: string,
  hint?: string,
])[] = [
  ['approvals', '需要审批'],
  ['questions', '模型提问', '模型等你输入或决定时'],
  ['completions', '任务完成'],
  ['failures', '任务出错或暂停'],
  ['updates', '有新版本'],
];

/**
 * 设置 → 通用 → 通知: which Windows notifications Aura shows. A conversation's notifications come only
 * while it is not in front.
 */
export function NotificationTile() {
  const api = window.aura?.v1?.notifications;
  const [preferences, setPreferences] = useState<NotificationPreferences>();
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const [error, setError] = useState<string>();
  useEffect(() => {
    let alive = true;
    void api
      ?.notificationPreferences({ kind: 'get' })
      .then((read) => {
        if (alive) setPreferences(read);
      })
      .catch(() => {
        if (alive) setError('通知设置没有读到，请稍后再试。');
      });
    return () => {
      alive = false;
    };
  }, [api]);
  const save = async (next: NotificationPreferences) => {
    if (savingRef.current || !api || !preferences) return;
    const before = preferences;
    savingRef.current = true;
    setSaving(true);
    setError(undefined);
    setPreferences(next);
    try {
      setPreferences(await api.notificationPreferences({ kind: 'set', preferences: next }));
    } catch (reason) {
      // The switch goes back to what is in force.
      setPreferences(before);
      setError(userMessage(reason, '通知设置没有保存，请重试。'));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };
  return (
    <Tile label="Windows 通知" name="通知">
      {SWITCHES.map(([kind, name, hint]) => (
        <SwitchRow
          checked={preferences?.[kind]}
          disabled={preferences === undefined || saving}
          hint={hint}
          key={kind}
          name={name}
          onChange={(checked) => preferences && void save({ ...preferences, [kind]: checked })}
        />
      ))}
      {error === undefined ? null : <p role="alert">{error}</p>}
    </Tile>
  );
}
