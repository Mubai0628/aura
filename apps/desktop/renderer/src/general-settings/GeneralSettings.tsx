import { useRef, useState } from 'react';
import type { BackgroundMotion, DefaultTerminal } from '@aura/contracts/generated';
import type { NotificationInput } from '../notification-center-store';
import type { useSecurityControl } from '../security-control-store';
import { NotificationTile } from '../notification-settings/NotificationTile';
import { Segmented } from '../ui/Segmented';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { PageAlert, SettingsPage, Tile, Tiles } from '../ui/SettingsPage';
import { useUiSettings } from '../ui-settings-store';
import { DefaultPermission } from './DefaultPermission';
import { IsolationTile } from './IsolationTile';
import { RuntimeTile } from './RuntimeTile';
import { ThemeChoice } from './ThemeChoice';
import { SpeechTile } from '../speech/SpeechTile';

const TERMINALS = [
  ['power_shell', 'PowerShell 7'],
  ['cmd', 'CMD'],
] as const satisfies readonly (readonly [DefaultTerminal, string])[];

const MOTIONS = [
  ['system', '跟随系统'],
  ['on', '开启'],
  ['off', '关闭'],
] as const satisfies readonly (readonly [BackgroundMotion, string])[];

/**
 * Settings → 通用: how the window looks, what a new conversation starts with, the programs Aura
 * runs on this computer, the isolation Windows gives them and the notifications it shows.
 */
export function GeneralSettings({
  coreReady,
  security,
  onNotify,
}: {
  coreReady: boolean;
  security: ReturnType<typeof useSecurityControl>;
  onNotify: (notification: NotificationInput) => void;
}) {
  const ui = useUiSettings();
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const [error, setError] = useState<string>();
  const ready = ui.snapshot?.revision != null && !saving && !ui.saving;
  const save = async (change: Partial<typeof ui.settings>) => {
    if (savingRef.current || ui.saving) return;
    savingRef.current = true;
    setSaving(true);
    try {
      setError(await ui.save({ ...ui.settings, ...change }));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };
  return (
    <SettingsPage title="通用">
      <Tiles
        left={
          <>
            <Tile name="外观">
              <ThemeChoice
                chosen={ui.settings.plugin_theme}
                disabled={!ready}
                onChoose={(name) => void save({ plugin_theme: name })}
              />
              <ValueRow name="背景动画">
                <Segmented
                  disabled={!ready}
                  label="背景动画"
                  options={MOTIONS}
                  value={ui.settings.background_motion ?? 'system'}
                  onChange={(value) => void save({ background_motion: value })}
                />
              </ValueRow>
              <SwitchRow
                checked={ui.snapshot && (ui.settings.high_frame_rate ?? true)}
                disabled={!ready}
                hint="按屏幕刷新率绘制，优先独显，重启生效"
                name="高帧模式"
                onChange={(value) => void save({ high_frame_rate: value })}
              />
            </Tile>
            <Tile name="新会话">
              <DefaultPermission coreReady={coreReady} onNotify={onNotify} />
              <ValueRow name="默认终端">
                <Segmented
                  disabled={!ready}
                  label="默认终端"
                  options={TERMINALS}
                  value={ui.settings.default_terminal}
                  onChange={(value) => void save({ default_terminal: value })}
                />
              </ValueRow>
            </Tile>
          </>
        }
        right={
          <>
            <RuntimeTile />
            <IsolationTile security={security} />
          </>
        }
        third={
          <>
            <NotificationTile />
            <SpeechTile />
            <Tile name="调试">
              <SwitchRow
                checked={ui.snapshot?.settings.show_debug_information}
                disabled={!ready}
                hint="会话顶部显示运行能力与工具记录"
                name="显示调试信息"
                onChange={(value) => void save({ show_debug_information: value })}
              />
            </Tile>
          </>
        }
      />
      {error || ui.snapshot?.issue || (ui.error && !ui.snapshot) ? (
        <PageAlert>
          {error ?? ui.snapshot?.issue ?? ui.error}
          {error === undefined && !ui.snapshot ? (
            <button className="button is-small" onClick={() => void ui.reload()} type="button">
              重试
            </button>
          ) : null}
        </PageAlert>
      ) : null}
    </SettingsPage>
  );
}
