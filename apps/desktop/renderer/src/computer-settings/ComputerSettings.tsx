import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  ComputerControlSettings as Settings,
  ComputerControlSettingsSnapshot,
  ComputerMode,
} from '@aura/contracts/generated';

import type { ResultEnvelope } from '../../../shared/aura-api';
import { userMessage } from '../agent-session/user-message';
import { useDraftModelChoices } from '../agent-session/useDraftModelChoices';
import { computerControl } from '../computer/bridge';
import { AddTile } from '../ui/AddTile';
import { Segmented } from '../ui/Segmented';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { GroupName, PageAlert, Tile, TileGrid } from '../ui/SettingsPage';
import { StopKeys } from './StopKeys';
import './computer-settings.css';

/** Where a new turn operates programs: on the user's desktop, or in a window of its own. */
const MODES = [
  ['foreground', '前台'],
  ['child_session', '小窗'],
] as const satisfies readonly (readonly [ComputerMode, string])[];

/** The longest edges a screenshot may be given, in pixels; Core takes 640 to 3840. */
const LONG_EDGES = [1024, 1568, 2048, 2560, 3840] as const;

const UNREADABLE = '读不到电脑操控的设置，请重试。';
const NOT_SAVED = '电脑操控的设置没有保存，请重试。';

const MODELS = [
  ['all', '能看图的'],
  ['named', '指定'],
] as const;

/** The last part of a path, the way the list names a program added without a name. */
const fileName = (path: string) =>
  path.slice(Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/')) + 1);

/**
 * 设置 → 高级功能 → 电脑操控: the switch, where new turns operate programs and the keys that take over,
 * the programs every conversation operates without asking, the programs added by path, what a
 * screenshot shows, what input may use, and which models get the tools.
 */
export function ComputerSettings({ coreReady }: { coreReady: boolean }) {
  const [snapshot, setSnapshot] = useState<ComputerControlSettingsSnapshot>();
  const [error, setError] = useState<string>();
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  // 指定 chosen before any model is ticked: nothing changes until one is.
  const [naming, setNaming] = useState(false);
  const models = useDraftModelChoices();

  const show = useCallback((result: ResultEnvelope<ComputerControlSettingsSnapshot>) => {
    if (result.ok) {
      setSnapshot(result.value);
      setError(undefined);
    } else setError(userMessage(result.error, UNREADABLE));
  }, []);
  const read = useCallback(async () => {
    try {
      const result = await computerControl()?.settings();
      if (result !== undefined) show(result);
    } catch {
      setError(UNREADABLE);
    }
  }, [show]);
  useEffect(() => {
    const api = computerControl();
    if (!coreReady || api === undefined) return;
    let live = true;
    void api.settings().then(
      (result) => {
        if (live) show(result);
      },
      () => {
        if (live) setError(UNREADABLE);
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, show]);

  const settings = snapshot?.settings;
  const ready = snapshot?.revision != null && !saving;
  const save = async (change: Partial<Settings>): Promise<boolean> => {
    const api = computerControl();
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
      const message = userMessage(result.error, NOT_SAVED);
      // Changed elsewhere, as by an approval card's 总是允许: the page shows what is saved now,
      // and still says why the change did not go in.
      if (result.error.message.includes('computer_settings.stale')) await read();
      setError(message);
      return false;
    } catch {
      setError(NOT_SAVED);
      return false;
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };

  const named = (settings?.models.length ?? 0) > 0 || naming;
  const sizes =
    settings && !LONG_EDGES.some((edge) => edge === settings.screenshot_long_edge)
      ? [...LONG_EDGES, settings.screenshot_long_edge].sort((a, b) => a - b)
      : LONG_EDGES;
  const toggle = (
    field: 'paint_others' | 'clipboard' | 'system_keys',
    name: string,
    hint?: string,
  ) => (
    <SwitchRow
      checked={settings?.[field]}
      disabled={!ready}
      hint={hint}
      name={name}
      onChange={(checked) => void save({ [field]: checked })}
    />
  );
  const allowed = settings?.always_allowed ?? [];
  const added = settings?.added ?? [];
  return (
    <section aria-label="电脑操控">
      <GroupName name="电脑操控" />
      <TileGrid>
        <Tile name="操控">
          <SwitchRow
            checked={settings?.enabled}
            disabled={!ready}
            label="启用电脑操控"
            name="启用"
            onChange={(enabled) => void save({ enabled })}
          />
          <ValueRow name="操控方式" hint="在你的桌面上，或在单独的小窗里">
            <Segmented
              disabled={!ready}
              label="操控方式"
              options={MODES}
              value={settings && (settings.mode ?? 'foreground')}
              onChange={(mode) => void save({ mode })}
            />
          </ValueRow>
          <StopKeys
            disabled={!ready}
            save={(keys) => save({ pip_stop_keys: keys })}
            value={settings?.pip_stop_keys ?? 'Ctrl+Alt+Q'}
          />
          <ValueRow name="可用的模型">
            <Segmented
              disabled={!ready}
              label="可用的模型"
              options={MODELS}
              value={settings && (named ? 'named' : 'all')}
              onChange={(choice) => {
                setNaming(choice === 'named');
                if (choice === 'all' && settings?.models.length) void save({ models: [] });
              }}
            />
          </ValueRow>
          {named ? (
            <ul aria-label="指定的模型" className="computer-models">
              {models.choices.map((model) => {
                const ticked = settings?.models.includes(model.id) ?? false;
                return (
                  <li key={model.id}>
                    <label>
                      <input
                        checked={ticked}
                        disabled={!ready}
                        type="checkbox"
                        onChange={() => {
                          const current = settings?.models ?? [];
                          const next = ticked
                            ? current.filter((id) => id !== model.id)
                            : [...current, model.id];
                          // None ticked is what 能看图的 means, and the page says so.
                          if (next.length === 0) setNaming(false);
                          void save({ models: next });
                        }}
                      />
                      <span className="setting-row-name">{model.label}</span>
                      <span className="setting-value">{model.provider}</span>
                    </label>
                  </li>
                );
              })}
            </ul>
          ) : null}
        </Tile>
        <Tile name="截图与输入">
          {toggle('paint_others', '涂掉其他程序', '截图里只留下正在操控的程序')}
          <ValueRow name="截图长边" hint="单位是像素">
            <select
              aria-label="截图长边"
              className="small-field"
              disabled={!ready}
              value={settings?.screenshot_long_edge ?? ''}
              onChange={(event) => void save({ screenshot_long_edge: Number(event.target.value) })}
            >
              {sizes.map((edge) => (
                <option key={edge} value={edge}>
                  {edge}
                </option>
              ))}
            </select>
          </ValueRow>
          {toggle('clipboard', '剪贴板', '模型可以读写剪贴板')}
          {toggle('system_keys', '系统组合键', '例如 Alt+Tab 和 Win 键')}
        </Tile>
        <AddTile
          disabled={!ready}
          items={allowed.map((app) => ({ id: app.app_id, name: app.name }))}
          name="总是允许的程序"
          onRemove={(id) =>
            void save({ always_allowed: allowed.filter((app) => app.app_id !== id) })
          }
        />
        <AddTile
          disabled={!ready}
          field="程序路径"
          items={added.map((app) => ({ id: app.path, name: app.name ?? fileName(app.path) }))}
          name="手动添加的程序"
          such={'C:\\Tools\\viewer.exe'}
          onAdd={(text) => save({ added: [...added, { path: text.replace(/^"(.*)"$/u, '$1') }] })}
          onRemove={(path) => void save({ added: added.filter((app) => app.path !== path) })}
        />
      </TileGrid>
      {coreReady ? null : <p className="page-note">Core 尚未就绪，电脑操控设置暂不可用。</p>}
      {error !== undefined || snapshot?.issue ? (
        <PageAlert>
          {error ?? snapshot?.issue}
          {snapshot === undefined ? (
            <button className="button is-small" onClick={() => void read()} type="button">
              重试
            </button>
          ) : null}
        </PageAlert>
      ) : null}
    </section>
  );
}
