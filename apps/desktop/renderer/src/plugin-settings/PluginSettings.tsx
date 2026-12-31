import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  HookEntryView,
  McpServerView,
  PluginOption,
  PluginPreview,
  PluginRegistryView,
  PluginView,
} from '@aura/contracts/generated';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { refusedAction } from '../agent-session/failure-text';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import type { SettingsSection } from '../app-shell-types';
import { formatBytes } from '../files/file-reads';
import { PluginStatusLine } from '../plugin-ui/PluginStatusLine';
import { usePluginStatuses } from '../plugin-ui/plugin-ui';
import { Item } from '../ui/Items';
import { ListArea } from '../ui/ListArea';
import { Mark } from '../ui/Mark';
import { PagedList } from '../ui/PagedList';
import { PageAlert, SettingsPage, type Notice } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { PluginDialog, type PluginAction, type PluginChange } from './PluginDialog';
import { pluginMark, pluginParts, pluginTrust } from './plugin-labels';
import { useServiceChanges } from './useServiceChanges';
import './plugin-settings.css';

const NONE: readonly never[] = [];

type Running = { servers: McpServerView[]; hooks: HookEntryView[]; issue?: string };

/** The running state of what the plugins bring was not read; the plugins themselves are fine. */
const RUNNING_NOT_READ = '运行情况暂时读不到';
const RUNNING_REST = '插件本身不受影响；请稍后刷新再看。';

/** 设置 → 插件: the installed plugins, what each brings, and the user's choices. */
export function PluginSettings({
  coreReady,
  onOpenSection,
}: {
  coreReady: boolean;
  onOpenSection?: ((section: SettingsSection) => void) | undefined;
}) {
  const [registry, setRegistry] = useState<PluginRegistryView>();
  const [loadError, setLoadError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string>();
  const busyRef = useRef(false);
  const [notice, setNotice] = useState<Notice>();
  // The plugin whose dialog is open, by name.
  const [opened, setOpened] = useState<string>();
  const [running, setRunning] = useState<Running>({ servers: [], hooks: [] });
  const [poll, setPoll] = useState(0);
  const statuses = usePluginStatuses();
  const relist = useCallback(() => setReload((value) => value + 1), []);
  useServiceChanges(coreReady, relist);
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void window.aura.v1.listPlugins({}).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setRegistry(result.value);
          setLoadError(undefined);
        } else setLoadError(userMessage(result.error, '插件列表读取失败，请重试。'));
      },
      (reason: unknown) => {
        if (live) setLoadError(userMessage(reason, '插件列表读取失败，请重试。'));
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, reload]);

  // How what the plugins bring is running: their servers and Hooks, read with the list and again
  // while a server is starting (the MCP page does the same).
  useEffect(() => {
    if (!coreReady || !registry) return;
    let live = true;
    void (async () => {
      try {
        const [servers, hooks] = await Promise.all([
          window.aura.v1.listMcpServers({}),
          window.aura.v1.listHooks({}),
        ]);
        if (!live) return;
        const issue = [servers, hooks]
          .map((result) =>
            result.ok ? undefined : refusedAction(result.error, RUNNING_NOT_READ, RUNNING_REST),
          )
          .find(Boolean);
        setRunning({
          servers: servers.ok ? servers.value.servers.filter((server) => server.plugin) : [],
          hooks: hooks.ok ? hooks.value.entries.filter((hook) => hook.plugin) : [],
          ...(issue ? { issue } : {}),
        });
      } catch (reason) {
        if (live)
          setRunning({
            servers: [],
            hooks: [],
            issue: refusedAction(reason, RUNNING_NOT_READ, RUNNING_REST),
          });
      }
    })();
    return () => {
      live = false;
    };
  }, [coreReady, registry, poll]);
  const starting = running.servers.some((server) => server.state === 'starting');
  useEffect(() => {
    if (!starting) return;
    const timer = setTimeout(() => setPoll((value) => value + 1), 1500);
    return () => clearTimeout(timer);
  }, [starting, running]);

  async function run(label: string, work: () => Promise<Notice | undefined>) {
    if (busyRef.current || busy) return false;
    busyRef.current = true;
    setBusy(label);
    setNotice(undefined);
    try {
      const outcome = await work();
      if (outcome) setNotice(outcome);
      if (outcome?.alert) setReload((value) => value + 1);
      return outcome?.alert === false;
    } catch (reason) {
      setNotice({ alert: true, text: userMessage(reason, '操作结果未确认，请刷新后核对。') });
      setReload((value) => value + 1);
      return false;
    } finally {
      busyRef.current = false;
      setBusy(undefined);
    }
  }
  const applied = (result: ResultEnvelope<PluginRegistryView>, done: string): Notice => {
    if (!result.ok)
      return { alert: true, text: userMessage(result.error, '插件设置没有改变；请刷新后重试。') };
    setRegistry(result.value);
    return { alert: false, text: done };
  };
  const revision = registry?.revision ?? 0;
  const plugins = registry?.plugins ?? NONE;
  const change = { expected_revision: revision };
  // A plugin that leaves the list, uninstalled here or no longer found, takes its dialog with it.
  const shown = opened === undefined ? undefined : plugins.find((plugin) => plugin.name === opened);
  /** The action under way on this plugin, shown on its button. */
  const working = (plugin: PluginView) =>
    busy?.endsWith(`:${plugin.name}`) ? busy.slice(0, busy.lastIndexOf(':')) : undefined;
  const close = () => setOpened(undefined);
  // A dialog shows what is done in it, never the outcome of an earlier action on another item.
  const openItem = (name: string) => {
    setNotice(undefined);
    setOpened(name);
  };

  const act = (plugin: PluginView, action: PluginAction) =>
    run(`${action}:${plugin.name}`, async () => {
      const api = window.aura.v1;
      const name = plugin.name;
      switch (action) {
        case 'enable':
        case 'disable':
          return applied(
            await api.setPluginEnabled({ ...change, name, enabled: action === 'enable' }),
            action === 'enable' ? `已启用 ${name}` : `已停用 ${name}`,
          );
        case 'untrust':
          return applied(await api.untrustPlugin({ ...change, name }), `已撤销对 ${name} 的信任`);
        case 'discard_update':
          return applied(
            await api.discardPluginUpdate({ ...change, name }),
            `已放弃 ${name} 的新版本`,
          );
        case 'folder': {
          // Main opens the folder Core lists for this plugin; the page never sends a path.
          const result = await api.openPluginDirectory({ name, pending: false });
          if (!result.ok)
            return {
              alert: true,
              text: userMessage(result.error, '没有打开文件夹；请刷新后重试。'),
            };
          return { alert: !result.value.completed, text: result.value.message };
        }
        case 'export': {
          // Main asks where to save it; Core writes the files it read there.
          const result = await api.exportPlugin({ name });
          if (!result.ok)
            return { alert: true, text: userMessage(result.error, '插件没有导出；请刷新后重试。') };
          const cancelled = !result.value.completed && result.value.message.startsWith('已取消');
          return { alert: !result.value.completed && !cancelled, text: result.value.message };
        }
        case 'uninstall': {
          const done = applied(await api.uninstallPlugin({ ...change, name }), `已卸载 ${name}`);
          // A plugin imported again later under the same name does not reopen this dialog.
          if (!done.alert) close();
          return done;
        }
      }
    });
  const configure = (plugin: PluginView, request: PluginChange, done: string) =>
    run(`configure:${plugin.name}`, async () =>
      applied(
        await window.aura.v1.configurePlugin({ ...request, ...change, name: plugin.name }),
        done,
      ),
    );
  // The value goes only on the secret channel; the answer names the new revision, so the list
  // is read again.
  const setSecret = (plugin: PluginView, option: PluginOption, bytes: Uint8Array) =>
    run(`secret:${plugin.name}`, async () => {
      const result = await window.aura.v1.setPluginSecret(
        { name: plugin.name, key: option.key },
        bytes,
      );
      relist();
      return result.ok
        ? { alert: false, text: `已保存 ${option.title}` }
        : {
            alert: true,
            text: userMessage(result.error, '保密设置没有确认保存，请重新填写。'),
          };
    });
  const trust = (shown: PluginPreview) =>
    run(`trust:${shown.plugin.name}`, async () =>
      applied(
        await window.aura.v1.trustPlugin({
          ...change,
          name: shown.plugin.name,
          pending: shown.pending,
          expected_fingerprint: shown.fingerprint ?? '',
        }),
        shown.pending ? `已更新并信任 ${shown.plugin.name}` : `已信任并启用 ${shown.plugin.name}`,
      ),
    );
  // Main shows the dialog; Core copies a folder or unpacks a ZIP file and checks it, or records a
  // folder a plugin is being written in where it is.
  const importFrom = (kind: 'folder' | 'archive' | 'development') =>
    run(`import:${kind}`, async () => {
      const chosen =
        kind === 'archive'
          ? await window.aura.v1.selectPluginArchive({})
          : await window.aura.v1.selectPluginDirectory({});
      if (!chosen.ok)
        return { alert: true, text: userMessage(chosen.error, '没有打开选择窗口；请重试。') };
      if (!chosen.value.path) return undefined;
      const request = { path: chosen.value.path, expected_revision: revision };
      return kind === 'development'
        ? applied(
            await window.aura.v1.addDevelopmentPlugin(request),
            '已添加开发中的插件；信任后生效',
          )
        : applied(await window.aura.v1.importPlugin(request), '已导入；信任后生效');
    });

  const locked = busy !== undefined;
  const row = (plugin: PluginView) => {
    const { name } = plugin;
    const { usable, needsTrust } = pluginTrust(plugin);
    const review = plugin.state === 'content_changed' ? '查看变化并重新信任' : '查看并信任';
    const status = statuses.find((entry) => entry.plugin === name);
    return (
      <Item
        key={name}
        lead={
          <ToggleSwitch
            checked={usable && !needsTrust && plugin.enabled}
            disabled={locked || !usable || needsTrust}
            label={`启用 ${name}`}
            onCheckedChange={(on) => void act(plugin, on ? 'enable' : 'disable')}
          />
        }
        name={name}
        state={plugin.state}
        tags={
          <>
            {plugin.development ? <span className="tag">开发中</span> : null}
            {plugin.pending_update ? <span className="tag">有新版本</span> : null}
            <Mark mark={pluginMark(plugin)} />
            {plugin.version ? <span className="setting-value">{plugin.version}</span> : null}
          </>
        }
        value={plugin.description ?? ''}
        facts={[...pluginParts(plugin.counts), ['大小', formatBytes(plugin.bytes)]]}
        actions={
          <>
            {needsTrust ? (
              <Stone
                disabled={locked}
                label={`${review} ${name}`}
                tip={review}
                tone="ink"
                onClick={() => openItem(name)}
              >
                <AppIcon name="shield" />
              </Stone>
            ) : null}
            <Stone label={`配置 ${name}`} tip="配置" onClick={() => openItem(name)}>
              <AppIcon name="settings" />
            </Stone>
          </>
        }
      >
        {status || plugin.problems.length ? (
          <>
            {status ? <PluginStatusLine entry={status} /> : null}
            {plugin.problems.length ? <p role="alert">{plugin.problems.join('；')}</p> : null}
          </>
        ) : null}
      </Item>
    );
  };
  const importButton = (
    kind: 'folder' | 'archive' | 'development',
    label: string,
    icon: 'plus' | 'import' | 'code',
  ) => (
    <Stone
      busy={busy === `import:${kind}`}
      disabled={!coreReady || locked}
      label={label}
      tone={icon === 'plus' ? 'ink' : undefined}
      onClick={() => void importFrom(kind)}
    >
      <AppIcon name={icon} />
    </Stone>
  );
  return (
    <SettingsPage
      title="插件"
      said={shown ? undefined : notice}
      actions={
        <>
          {importButton('development', '添加开发中的插件', 'code')}
          {importButton('archive', '导入 ZIP', 'import')}
          <Stone label="刷新" onClick={relist}>
            <AppIcon name="refresh" />
          </Stone>
          {importButton('folder', '导入文件夹', 'plus')}
        </>
      }
    >
      {registry?.issue ? <PageAlert>{registry.issue}</PageAlert> : null}
      {running.issue ? <p className="page-note">{running.issue}</p> : null}
      <ListArea
        icon="puzzle"
        coreReady={coreReady}
        empty={plugins.length === 0}
        error={loadError}
        noun="插件"
        read={registry !== undefined}
        onRetry={relist}
      >
        <PagedList className="items" items={plugins} label="插件" row={row} />
      </ListArea>
      {shown ? (
        <PluginDialog
          key={shown.name}
          busy={locked}
          hooks={running.hooks.filter((hook) => hook.plugin === shown.name)}
          plugin={shown}
          said={notice}
          servers={running.servers.filter((server) => server.plugin === shown.name)}
          working={working(shown)}
          onAction={(action) => void act(shown, action)}
          onClose={close}
          onConfigure={(request, done) => configure(shown, request, done)}
          onOpenSection={
            onOpenSection &&
            ((section) => {
              close();
              onOpenSection(section);
            })
          }
          onSetSecret={(option, bytes) => setSecret(shown, option, bytes)}
          onTrust={(review) => void trust(review)}
        />
      ) : null}
    </SettingsPage>
  );
}
