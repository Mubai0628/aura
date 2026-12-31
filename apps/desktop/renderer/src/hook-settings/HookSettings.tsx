import { useEffect, useRef, useState } from 'react';
import type {
  HookEntryView,
  HookMoveDirection,
  HookPreview,
  HookRegistryView,
} from '@aura/contracts/generated';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { Item } from '../ui/Items';
import { ListArea } from '../ui/ListArea';
import { Mark } from '../ui/Mark';
import { PagedList } from '../ui/PagedList';
import { SettingsPage, type Notice } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { HookDialog, HookFormatDialog } from './HookDialog';
import {
  folderName,
  hookEventLabel,
  hookEvents,
  hookMark,
  hookName,
  hookReview,
} from './hook-labels';
import './hook-settings.css';

const NONE: readonly never[] = [];

type HookChange = 'enable' | 'disable' | 'untrust' | 'remove';

/** 设置 → Hook: add, trust, order and inspect the user's lifecycle Hooks. */
export function HookSettings({ coreReady }: { coreReady: boolean }) {
  const [registry, setRegistry] = useState<HookRegistryView>();
  const [loadError, setLoadError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string>();
  const busyRef = useRef(false);
  const [notice, setNotice] = useState<Notice>();
  // The folder whose dialog is open: a listed Hook's, or one being added.
  const [opened, setOpened] = useState<string>();
  const [adding, setAdding] = useState(false);
  const [format, setFormat] = useState(false);
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void window.aura.v1.listHooks({}).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setRegistry(result.value);
          setLoadError(undefined);
        } else setLoadError(userMessage(result.error, 'Hook 列表读取失败，请重试。'));
      },
      (reason: unknown) => {
        if (live) setLoadError(userMessage(reason, 'Hook 列表读取失败，请重试。'));
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, reload]);

  /** One user action at a time; a refusal reloads the list so the page shows the truth. */
  async function run(label: string, work: () => Promise<Notice | undefined>) {
    if (busyRef.current || busy) return;
    busyRef.current = true;
    setBusy(label);
    setNotice(undefined);
    try {
      const outcome = await work();
      if (outcome) setNotice(outcome);
      if (outcome?.alert) setReload((value) => value + 1);
    } catch (reason) {
      setNotice({ alert: true, text: userMessage(reason, '操作结果未确认，请刷新后核对。') });
      setReload((value) => value + 1);
    } finally {
      busyRef.current = false;
      setBusy(undefined);
    }
  }
  const applied = (result: ResultEnvelope<HookRegistryView>, done: string): Notice => {
    if (!result.ok)
      return { alert: true, text: userMessage(result.error, 'Hook 设置没有改变；请刷新后重试。') };
    setRegistry(result.value);
    return { alert: false, text: done };
  };
  const revision = registry?.revision ?? 0;

  const close = () => {
    setOpened(undefined);
    setAdding(false);
  };
  // A dialog shows what is done in it, never the outcome of an earlier action on another item.
  const openItem = (path: string) => {
    setNotice(undefined);
    setOpened(path);
  };
  const add = () =>
    run('add', async () => {
      const selected = await window.aura.v1.selectHookDirectory({});
      if (!selected.ok)
        return { alert: true, text: userMessage(selected.error, '没有打开选择窗口；请重试。') };
      if (!selected.value.path) return undefined;
      setAdding(true);
      setOpened(selected.value.path);
      return undefined;
    });
  const trust = (shown: HookPreview) =>
    run(`trust:${shown.path}`, async () => {
      const listed = registry?.entries.find((entry) => entry.path === shown.path);
      const name = shown.definition?.name ?? folderName(shown.path);
      const result = await window.aura.v1.trustHook({
        path: shown.path,
        expected_fingerprint: shown.fingerprint ?? '',
        // Trusting again keeps a stopped Hook stopped; a new one starts enabled.
        enabled: listed ? listed.enabled : true,
        expected_revision: revision,
      });
      if (result.ok) close();
      return applied(result, listed ? `已重新信任 ${name}` : `已信任并启用 ${name}`);
    });
  const change = (entry: HookEntryView, action: HookChange | HookMoveDirection) =>
    run(`${action}:${entry.path}`, async () => {
      const name = hookName(entry);
      const request = { path: entry.path, expected_revision: revision };
      const api = window.aura.v1;
      switch (action) {
        case 'enable':
        case 'disable':
          return applied(
            await api.setHookEnabled({ ...request, enabled: action === 'enable' }),
            action === 'enable' ? `已启用 ${name}` : `已停用 ${name}`,
          );
        case 'untrust':
          return applied(await api.untrustHook(request), `已撤销对 ${name} 的信任`);
        case 'remove': {
          const done = applied(await api.removeHook(request), `已从列表移除 ${name}，文件夹未删除`);
          // A folder added again later does not reopen this dialog.
          if (!done.alert) close();
          return done;
        }
        default:
          return applied(
            await api.moveHook({ ...request, direction: action }),
            `已调整 ${name} 的顺序`,
          );
      }
    });

  const entries = registry?.entries ?? NONE;
  const locked = busy !== undefined;
  const shown = entries.find((entry) => entry.path === opened);
  // A Hook that leaves the list, removed here or no longer found, takes its dialog with it.
  const dialog = opened !== undefined && (shown !== undefined || adding);
  const row = (entry: HookEntryView, index: number) => {
    const name = hookName(entry);
    // A plugin's Hook is trusted with its plugin and runs after the user's own.
    const plugin = entry.plugin ?? undefined;
    const review = plugin ? undefined : hookReview(entry);
    return (
      <Item
        key={entry.path}
        about={hookEvents(entry)}
        state={entry.state}
        lead={
          <>
            <ToggleSwitch
              checked={entry.state === 'ready'}
              disabled={locked || (entry.state !== 'ready' && entry.state !== 'disabled')}
              label={`启用 ${name}`}
              onCheckedChange={(on) => void change(entry, on ? 'enable' : 'disable')}
            />
            <span className="item-order">{index + 1}</span>
          </>
        }
        name={name}
        value={entry.definition?.description || hookEvents(entry)}
        facts={[
          ['时机', entry.definition?.events.map(hookEventLabel).join('、')],
          ['时限', entry.definition && `${entry.definition.timeout_ms / 1000} 秒`],
          ['版本', entry.definition?.version],
        ]}
        tags={
          <>
            <Mark mark={hookMark(entry.state)} />
            {plugin ? <span className="tag">插件 {plugin}</span> : null}
          </>
        }
        actions={
          <>
            {review ? (
              <Stone
                disabled={locked}
                label={`${review} ${name}`}
                tip={review}
                tone="ink"
                onClick={() => openItem(entry.path)}
              >
                <AppIcon name="shield" />
              </Stone>
            ) : null}
            {plugin ? null : (
              <>
                <Stone
                  disabled={locked || index === 0}
                  label={`上移 ${name}`}
                  tip="上移"
                  onClick={() => void change(entry, 'up')}
                >
                  <span className="is-upward">
                    <AppIcon name="arrow-down" />
                  </span>
                </Stone>
                <Stone
                  disabled={
                    locked || index === entries.length - 1 || entries[index + 1]?.plugin != null
                  }
                  label={`下移 ${name}`}
                  tip="下移"
                  onClick={() => void change(entry, 'down')}
                >
                  <AppIcon name="arrow-down" />
                </Stone>
              </>
            )}
            <Stone label={`配置 ${name}`} tip="配置" onClick={() => openItem(entry.path)}>
              <AppIcon name="settings" />
            </Stone>
          </>
        }
      >
        {entry.problems.length ? <p role="alert">{entry.problems.join('；')}</p> : null}
      </Item>
    );
  };

  return (
    <SettingsPage
      title="Hook"
      said={dialog ? undefined : notice}
      actions={
        <>
          <Stone label="Hook 包格式" onClick={() => setFormat(true)}>
            <AppIcon name="help" />
          </Stone>
          <Stone label="刷新" onClick={() => setReload((value) => value + 1)}>
            <AppIcon name="refresh" />
          </Stone>
          <Stone
            disabled={!coreReady || locked}
            label="添加 Hook"
            tone="ink"
            onClick={() => void add()}
          >
            <AppIcon name="plus" />
          </Stone>
        </>
      }
    >
      <ListArea
        icon="activity"
        coreReady={coreReady}
        empty={entries.length === 0}
        error={loadError}
        noun=" Hook"
        read={registry !== undefined}
        onRetry={() => setReload((value) => value + 1)}
      >
        <PagedList className="items" items={entries} label="Hook 执行顺序" row={row} />
      </ListArea>
      {dialog ? (
        <HookDialog
          key={opened}
          busy={locked}
          entry={shown}
          path={opened}
          said={notice}
          onClose={close}
          onRemove={() => shown && void change(shown, 'remove')}
          onTrust={(preview) => void trust(preview)}
          onUntrust={() => shown && void change(shown, 'untrust')}
        />
      ) : null}
      {format ? <HookFormatDialog onClose={() => setFormat(false)} /> : null}
    </SettingsPage>
  );
}
