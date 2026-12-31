import { useCallback, useEffect, useState } from 'react';
import type { ComputerControlSettingsSnapshot } from '@aura/contracts/generated';
import { userMessage } from '../agent-session/user-message';
import { computerControl } from '../computer/bridge';
import { StopKeys } from '../computer-settings/StopKeys';
import {
  SHORTCUT_BY_ID,
  SHORTCUT_DEFINITIONS,
  SHORTCUT_GROUPS,
  type ShortcutId,
} from '../shortcuts/shortcut-keys';
import {
  hasCustomShortcuts,
  resetAllShortcuts,
  resetShortcut,
  setShortcut,
  useShortcuts,
  type ExternalShortcutBinding,
} from '../shortcuts/shortcut-store';
import { ValueRow } from '../ui/SettingRow';
import { PageAlert, SettingsPage, Tile, Tiles, type Notice } from '../ui/SettingsPage';
import { ShortcutRecorder } from './ShortcutRecorder';
import './shortcut-settings.css';

const FIXED_SHORTCUTS: readonly { name: string; hint: string; keys: string }[] = [
  { name: '发送 / 加入下一轮队列', hint: '空闲时直接发送，运行中放入队列', keys: 'Enter' },
  { name: '输入框内换行', hint: '在当前光标位置插入换行', keys: 'Shift+Enter' },
  { name: '关闭弹窗或菜单', hint: '取消当前弹层、下拉菜单或快捷键录入', keys: 'Esc' },
];

interface PendingConflict {
  id: ShortcutId;
  binding: string;
  reason: string;
  conflictId?: ShortcutId | undefined;
}

/**
 * 设置 → 快捷键: configures renderer shortcuts (including direct append send) alongside Core's
 * global computer-control stop hotkey.
 */
export function ShortcutSettings({ coreReady }: { coreReady: boolean }) {
  const shortcuts = useShortcuts();
  const [said, setSaid] = useState<Notice>();
  const [conflict, setConflict] = useState<PendingConflict>();
  const [computerSnap, setComputerSnap] = useState<ComputerControlSettingsSnapshot>();
  const [computerSaving, setComputerSaving] = useState(false);
  const [computerError, setComputerError] = useState<string>();

  const loadComputer = useCallback(async () => {
    const api = computerControl();
    if (!coreReady || api === undefined) return;
    try {
      const result = await api.settings();
      if (result.ok) {
        setComputerSnap(result.value);
        setComputerError(undefined);
      } else {
        setComputerError(userMessage(result.error, '读不到电脑操控的停止快捷键。'));
      }
    } catch {
      setComputerError('读不到电脑操控的停止快捷键。');
    }
  }, [coreReady]);

  useEffect(() => {
    const api = computerControl();
    if (!coreReady || api === undefined) return;
    let active = true;
    void api.settings().then(
      (result) => {
        if (!active) return;
        if (result.ok) {
          setComputerSnap(result.value);
          setComputerError(undefined);
        } else {
          setComputerError(userMessage(result.error, '读不到电脑操控的停止快捷键。'));
        }
      },
      () => {
        if (active) setComputerError('读不到电脑操控的停止快捷键。');
      },
    );
    return () => {
      active = false;
    };
  }, [coreReady]);

  const externalBindings: ExternalShortcutBinding[] = computerSnap?.settings.pip_stop_keys
    ? [{ name: '电脑操控停止快捷键', key: computerSnap.settings.pip_stop_keys }]
    : [];

  const applyBinding = (id: ShortcutId, binding: string, replaceConflicts = false) => {
    const result = setShortcut(id, binding, { replaceConflicts, externalBindings });
    if (!result.ok) {
      setSaid(undefined);
      setConflict({ id, binding, reason: result.reason, conflictId: result.conflictId });
      return;
    }
    setConflict(undefined);
    const label = SHORTCUT_BY_ID[id].name;
    setSaid({
      alert: false,
      text: binding ? `已将「${label}」设为 ${binding}` : `已清空「${label}」快捷键`,
    });
  };

  const applyReset = (id: ShortcutId) => {
    const result = resetShortcut(id);
    if (!result.ok) {
      setSaid(undefined);
      setConflict({
        id,
        binding: SHORTCUT_BY_ID[id].defaultKey,
        reason: result.reason,
        conflictId: result.conflictId,
      });
      return;
    }
    setConflict(undefined);
    setSaid({
      alert: false,
      text: `已恢复「${SHORTCUT_BY_ID[id].name}」为 ${SHORTCUT_BY_ID[id].defaultKey}`,
    });
  };

  const saveStopKeys = async (keys: string): Promise<boolean> => {
    const api = computerControl();
    if (api === undefined || !computerSnap || computerSnap.revision == null) return false;
    setComputerSaving(true);
    try {
      const result = await api.updateSettings({
        expected_revision: computerSnap.revision,
        settings: { ...computerSnap.settings, pip_stop_keys: keys },
      });
      if (result.ok) {
        setComputerSnap(result.value);
        setComputerError(undefined);
        setSaid({ alert: false, text: `已将「电脑操控停止快捷键」设为 ${keys}` });
        return true;
      }
      if (result.error.message.includes('computer_settings.stale')) await loadComputer();
      setComputerError(userMessage(result.error, '停止快捷键没有保存，请重试。'));
      return false;
    } catch {
      setComputerError('停止快捷键没有保存，请重试。');
      return false;
    } finally {
      setComputerSaving(false);
    }
  };

  const renderGroup = (groupId: (typeof SHORTCUT_GROUPS)[number]['id']) => {
    const group = SHORTCUT_GROUPS.find((entry) => entry.id === groupId)!;
    const defs = SHORTCUT_DEFINITIONS.filter((def) => def.group === groupId);
    return (
      <Tile key={group.id} name={group.title}>
        {defs.map((def) => (
          <ShortcutRecorder
            definition={def}
            key={def.id}
            onCapture={(binding) => applyBinding(def.id, binding)}
            onClear={() => applyBinding(def.id, '')}
            onReset={() => applyReset(def.id)}
            value={shortcuts[def.id]}
          />
        ))}
      </Tile>
    );
  };

  return (
    <SettingsPage
      actions={
        <button
          className="button is-small"
          disabled={!hasCustomShortcuts(shortcuts)}
          onClick={() => {
            resetAllShortcuts();
            setConflict(undefined);
            setSaid({ alert: false, text: '已将全部快捷键恢复为默认' });
          }}
          type="button"
        >
          全部恢复默认
        </button>
      }
      said={said}
      title="快捷键"
    >
      {conflict ? (
        <PageAlert>
          <span className="shortcut-conflict-bar">
            <span>{conflict.reason}</span>
            {conflict.conflictId ? (
              <button
                className="shortcut-action-button"
                onClick={() => applyBinding(conflict.id, conflict.binding, true)}
                type="button"
              >
                改绑到此项
              </button>
            ) : null}
          </span>
        </PageAlert>
      ) : null}
      {computerError ? <PageAlert>{computerError}</PageAlert> : null}
      <Tiles
        left={
          <>
            {renderGroup('composer')}
            {renderGroup('navigation')}
          </>
        }
        right={
          <>
            {renderGroup('tools')}
            <Tile name="全局与固定按键">
              <StopKeys
                disabled={!coreReady || computerSnap?.revision == null || computerSaving}
                save={saveStopKeys}
                value={computerSnap?.settings.pip_stop_keys ?? 'Ctrl+Alt+Q'}
              />
              {FIXED_SHORTCUTS.map((item) => (
                <ValueRow hint={item.hint} key={item.name} name={item.name}>
                  <kbd className="shortcut-fixed-kbd">{item.keys}</kbd>
                </ValueRow>
              ))}
            </Tile>
          </>
        }
      />
    </SettingsPage>
  );
}
