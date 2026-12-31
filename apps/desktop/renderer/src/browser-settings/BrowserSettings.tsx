import { useEffect, useRef, useState } from 'react';
import type {
  BrowserSettings as Settings,
  BrowserSettingsSnapshot,
} from '@aura/contracts/generated';

import { userMessage } from '../agent-session/user-message';
import { refusedAction } from '../agent-session/failure-text';
import { browserApi } from '../browser/browser-store';
import { AddTile } from '../ui/AddTile';
import { GuardedChoice } from '../ui/GuardedChoice';
import { SwitchRow } from '../ui/SettingRow';
import { GroupName, PageAlert, Tile, TileGrid } from '../ui/SettingsPage';
import { BrowserAccounts } from './BrowserAccounts';
import { ChromeSettings } from './ChromeSettings';

/** The settings were not read: why, and that they cannot be changed until they are. */
const SETTINGS_NOT_READ = (error: unknown): string =>
  refusedAction(error, '浏览器设置没有读到', '暂时不能修改；请点“重试”。');

type SiteField = 'allowed_sites' | 'blocked_sites';
const LISTS: Record<SiteField, string> = {
  allowed_sites: '只读会话可直接打开',
  blocked_sites: '阻止的网站',
};

/** All that allowing it means, beside the question. */
export const DEBUGGING_RISK =
  '开启后，模型可调试普通网页并查看网络记录。脚本能以页面身份读写网站数据。登录、用户接管或检测到受保护数据时暂停调试。公网网页的脚本仍须逐次审批。';

const DEBUGGING = [
  ['ask', '逐次审批'],
  ['blocked', '禁止'],
  ['allowed', '长期允许'],
] as const;

/** Core names the list and the site; the page says it in its own words. */
const readable = (message: string) =>
  message.replace(
    /^.*?(allowed_sites|blocked_sites): /u,
    (_all, field: SiteField) => `${LISTS[field]}：`,
  );

/**
 * 设置 → 高级功能 → 浏览器: the browser switch, whether the model may debug web pages, Chrome, the sites
 * a ReadOnly session opens without asking and the sites never loaded.
 */
export function BrowserSettings({ coreReady }: { coreReady: boolean }) {
  const [snapshot, setSnapshot] = useState<BrowserSettingsSnapshot>();
  const [error, setError] = useState<string>();
  // The settings read that failed, with the attempt that reads them again.
  const [unread, setUnread] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);

  useEffect(() => {
    const api = browserApi();
    if (!coreReady || api === undefined) return;
    let live = true;
    void api.getSettings().then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setSnapshot(result.value);
          setUnread(undefined);
        } else setUnread(SETTINGS_NOT_READ(result.error));
      },
      (reason: unknown) => {
        if (live) setUnread(SETTINGS_NOT_READ(reason));
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, attempt]);

  const settings = snapshot?.settings;
  const ready = snapshot?.revision != null && !saving;
  const save = async (change: Partial<Settings>): Promise<boolean> => {
    const api = browserApi();
    if (
      savingRef.current ||
      api === undefined ||
      settings === undefined ||
      snapshot?.revision == null
    )
      return false;
    savingRef.current = true;
    setSaving(true);
    try {
      const result = await api.updateSettings({
        expected_revision: snapshot.revision,
        settings: { ...settings, ...change },
      });
      if (result.ok) {
        setSnapshot(result.value);
        setError(undefined);
        return true;
      }
      setError(readable(userMessage(result.error, '浏览器设置没有保存，请重试。')));
      return false;
    } catch (reason) {
      setError(readable(userMessage(reason, '浏览器设置没有保存，请重试。')));
      return false;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };
  const sites = (field: SiteField) => {
    const list = settings?.[field] ?? [];
    return (
      <AddTile
        disabled={!ready}
        items={list.map((site) => ({ id: site, name: site }))}
        name={LISTS[field]}
        such="example.com"
        onAdd={(site) => save({ [field]: [...list, site] })}
        onRemove={(site) => void save({ [field]: list.filter((item) => item !== site) })}
      />
    );
  };

  return (
    <section aria-label="浏览器">
      <GroupName name="浏览器" />
      <TileGrid>
        <Tile actions={<BrowserAccounts ready={ready} />} name="内置浏览器">
          <SwitchRow
            checked={settings?.enabled}
            disabled={!ready}
            label="启用内置浏览器"
            name="启用"
            onChange={(enabled) => void save({ enabled })}
          />
          <GuardedChoice
            about={DEBUGGING_RISK}
            ask="脚本能读写网站数据和登录状态，允许？"
            disabled={!ready}
            guarded="allowed"
            hint="运行脚本、读取网络记录"
            name="模型网页调试"
            options={DEBUGGING}
            value={
              settings &&
              (settings.debugging_blocked ? 'blocked' : settings.debugging ? 'allowed' : 'ask')
            }
            yes="允许"
            onChange={(choice) =>
              void save({
                debugging: choice === 'allowed',
                debugging_blocked: choice === 'blocked',
              })
            }
          />
        </Tile>
        <ChromeSettings coreReady={coreReady} />
        {sites('allowed_sites')}
        {sites('blocked_sites')}
      </TileGrid>
      {unread === undefined ? null : (
        <PageAlert>
          {unread}
          <button
            className="button is-small"
            onClick={() => setAttempt((value) => value + 1)}
            type="button"
          >
            重试
          </button>
        </PageAlert>
      )}
      {error !== undefined || snapshot?.issue ? (
        <PageAlert>{error ?? snapshot?.issue}</PageAlert>
      ) : null}
    </section>
  );
}
