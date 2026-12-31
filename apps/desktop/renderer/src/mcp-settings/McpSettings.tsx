import { useEffect, useRef, useState } from 'react';
import type { McpRegistryView, McpServerView } from '@aura/contracts/generated';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { Item } from '../ui/Items';
import { ListArea } from '../ui/ListArea';
import { Mark } from '../ui/Mark';
import { PagedList } from '../ui/PagedList';
import { SettingsPage, type Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { McpDialog, Problems, type McpChange } from './McpDialog';
import { McpServerForm } from './McpServerForm';
import { mcpMark, mcpNeedsTrust, mcpSwitchable, transportSummary } from './mcp-labels';
import './mcp-settings.css';

const NONE: readonly never[] = [];

/** 设置 → MCP: add servers, trust what they run, switch them and see their tools. */
export function McpSettings({ coreReady }: { coreReady: boolean }) {
  const [registry, setRegistry] = useState<McpRegistryView>();
  const [loadError, setLoadError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string>();
  const busyRef = useRef(false);
  const [notice, setNotice] = useState<Notice>();
  const [adding, setAdding] = useState(false);
  const [opened, setOpened] = useState<string>();
  const [editing, setEditing] = useState<string>();
  const [refreshed, setRefreshed] = useState(0);
  const [signInLink, setSignInLink] = useState<{ id: string; url: string }>();
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void window.aura.v1.listMcpServers({}).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setRegistry(result.value);
          setLoadError(undefined);
        } else setLoadError(userMessage(result.error, 'MCP 服务器列表读取失败，请重试。'));
      },
      (reason: unknown) => {
        if (live) setLoadError(userMessage(reason, 'MCP 服务器列表读取失败，请重试。'));
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, reload]);
  // A server that is starting, or a sign-in that waits for the browser, is read again until
  // it settles.
  const starting =
    registry?.servers.some(
      (server) => server.state === 'starting' || server.sign_in?.pending === true,
    ) ?? false;
  useEffect(() => {
    if (!starting) return;
    const timer = setTimeout(() => setReload((value) => value + 1), 1500);
    return () => clearTimeout(timer);
  }, [starting, registry]);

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
  const applied = (result: ResultEnvelope<McpRegistryView>, done: string): Notice => {
    if (!result.ok)
      return { alert: true, text: userMessage(result.error, 'MCP 设置没有改变；请刷新后重试。') };
    setRegistry(result.value);
    return { alert: false, text: done };
  };
  const revision = registry?.revision ?? 0;
  const servers = registry?.servers ?? NONE;
  // A server that leaves the list, removed here or no longer found, takes its dialog with it.
  const shown =
    opened === undefined ? undefined : servers.find((server) => server.config.id === opened);
  // A dialog shows what is done in it, never the outcome of an earlier action on another item.
  const openItem = (id: string) => {
    setNotice(undefined);
    setOpened(id);
  };
  const close = () => {
    setOpened(undefined);
    setEditing(undefined);
  };
  const saved = (next: McpRegistryView, id: string) => {
    setRegistry(next);
    const state = next.servers.find((server) => server.config.id === id)?.state;
    const waits = state === 'not_trusted' || state === 'config_changed';
    setNotice({ alert: false, text: waits ? `已保存 ${id}；信任后才会启动` : `已保存 ${id}` });
  };

  const trust = (server: McpServerView) =>
    run(`trust:${server.config.id}`, async () => {
      return applied(
        await window.aura.v1.trustMcpServer({
          id: server.config.id,
          expected_fingerprint: server.fingerprint ?? '',
          expected_revision: revision,
        }),
        `已信任并启用 ${server.config.display_name}`,
      );
    });
  const change = (server: McpServerView, action: McpChange) =>
    run(`${action}:${server.config.id}`, async () => {
      const request = { id: server.config.id, expected_revision: revision };
      const api = window.aura.v1;
      const name = server.config.display_name;
      switch (action) {
        case 'enable':
        case 'disable':
          return applied(
            await api.setMcpServerEnabled({ ...request, enabled: action === 'enable' }),
            action === 'enable' ? `已启用 ${name}` : `已停用 ${name}`,
          );
        case 'untrust':
          return applied(await api.untrustMcpServer(request), `已撤销对 ${name} 的信任`);
        case 'remove': {
          const done = applied(await api.removeMcpServer(request), `已移除 ${name}`);
          // A server added again later under the same ID does not reopen this dialog.
          if (!done.alert) close();
          return done;
        }
        case 'restore':
          return applied(await api.restoreMcpPluginDefault(request), `已恢复 ${name} 的插件配置`);
      }
    });
  const signIn = (server: McpServerView) =>
    run(`sign-in:${server.config.id}`, async () => {
      const result = await window.aura.v1.signInMcpServer({ id: server.config.id });
      setReload((value) => value + 1);
      if (!result.ok)
        return { alert: true, text: userMessage(result.error, '没有打开登录页面；请刷新后重试。') };
      setSignInLink({ id: server.config.id, url: result.value.authorization_url });
      if (result.value.browser_opened === false)
        return {
          alert: true,
          text: '没能打开系统浏览器（可能没有设置默认浏览器），登录还没开始；请复制下面的链接到浏览器中打开，完成后这里会自动更新。',
        };
      return {
        alert: false,
        text: `已在浏览器中打开 ${result.value.authorization_server} 的登录页面；完成后这里会自动更新`,
      };
    });
  const signOut = (server: McpServerView) =>
    run(`sign-out:${server.config.id}`, async () =>
      applied(
        await window.aura.v1.signOutMcpServer({ id: server.config.id }),
        `已退出 ${server.config.display_name} 的登录`,
      ),
    );
  const test = (server: McpServerView) =>
    run(`refresh:${server.config.id}`, async () => {
      const result = await window.aura.v1.refreshMcpServer({ id: server.config.id });
      setReload((value) => value + 1);
      setRefreshed((value) => value + 1);
      if (!result.ok)
        return { alert: true, text: userMessage(result.error, '这次检测没有完成；请刷新后重试。') };
      return result.value.server.state === 'ready'
        ? {
            alert: false,
            text: `${server.config.display_name} 连接成功，列出 ${result.value.tools.length} 个工具`,
          }
        : {
            alert: true,
            text: `${server.config.display_name} 没有连接成功：${result.value.server.last_error ?? '请查看错误输出'}`,
          };
    });

  const locked = busy !== undefined;
  const dialog = shown !== undefined || adding;
  const row = (server: McpServerView) => {
    const { config } = server;
    const name = config.display_name;
    const review =
      mcpNeedsTrust(server) && server.fingerprint
        ? server.state === 'config_changed'
          ? '查看并重新信任'
          : '查看并信任'
        : undefined;
    const switchable = mcpSwitchable(server);
    const stopped = server.problems.length > 0 || (server.state === 'failed' && server.last_error);
    return (
      <Item
        code
        key={config.id}
        about={config.id}
        lead={
          <ToggleSwitch
            checked={switchable && config.enabled}
            disabled={locked || !switchable}
            label={`启用 ${name}`}
            onCheckedChange={(on) => void change(server, on ? 'enable' : 'disable')}
          />
        }
        name={name}
        state={server.state}
        tags={
          <>
            {server.plugin ? <span className="tag">插件 {server.plugin}</span> : null}
            {server.plugin_changed ? <span className="tag">已修改</span> : null}
            <Mark mark={mcpMark(server)} />
          </>
        }
        value={transportSummary(config)}
        facts={[
          ['连接', config.transport.type === 'stdio' ? '本机程序' : 'HTTP'],
          ['运行中', server.running_instances],
          ['版本', server.server_version],
          ['协议', server.protocol_version],
        ]}
        actions={
          <>
            {review ? (
              <Stone
                disabled={locked}
                label={`${review} ${name}`}
                tip={review}
                tone="ink"
                onClick={() => openItem(config.id)}
              >
                <AppIcon name="shield" />
              </Stone>
            ) : null}
            <Stone label={`配置 ${name}`} tip="配置" onClick={() => openItem(config.id)}>
              <AppIcon name="settings" />
            </Stone>
          </>
        }
      >
        {stopped ? <Problems server={server} /> : null}
      </Item>
    );
  };

  return (
    <SettingsPage
      title="MCP"
      said={dialog ? undefined : notice}
      actions={
        <>
          <Stone label="刷新" onClick={() => setReload((value) => value + 1)}>
            <AppIcon name="refresh" />
          </Stone>
          <Stone
            disabled={!coreReady || locked}
            label="添加服务器"
            tone="ink"
            onClick={() => {
              setNotice(undefined);
              setAdding(true);
            }}
          >
            <AppIcon name="plus" />
          </Stone>
        </>
      }
    >
      <ListArea
        icon="plug"
        coreReady={coreReady}
        empty={servers.length === 0}
        error={loadError}
        noun=" MCP 服务器"
        read={registry !== undefined}
        onRetry={() => setReload((value) => value + 1)}
      >
        <PagedList className="items" items={servers} label="MCP 服务器" row={row} />
      </ListArea>
      {adding ? (
        <SmallDialog className="mcp-dialog" title="添加服务器" onClose={() => setAdding(false)}>
          <McpServerForm
            revision={revision}
            onSaved={(next, id) => {
              setAdding(false);
              saved(next, id);
            }}
          />
        </SmallDialog>
      ) : null}
      {shown ? (
        <McpDialog
          key={shown.config.id}
          busy={busy}
          form={
            editing === shown.config.id ? (
              <McpServerForm
                initial={shown.config}
                revision={revision}
                onCancel={() => setEditing(undefined)}
                onSaved={(next, id) => {
                  setEditing(undefined);
                  saved(next, id);
                }}
              />
            ) : undefined
          }
          link={signInLink?.id === shown.config.id ? signInLink.url : undefined}
          refreshed={refreshed}
          said={notice}
          server={shown}
          onChange={(action) => void change(shown, action)}
          onClose={close}
          onEdit={() => {
            setNotice(undefined);
            setEditing(shown.config.id);
          }}
          onSecretSaved={(text, alert) => {
            setNotice({ alert, text });
            setReload((value) => value + 1);
          }}
          onSignIn={() => void signIn(shown)}
          onSignOut={() => void signOut(shown)}
          onTest={() => void test(shown)}
          onTrust={() => void trust(shown)}
        />
      ) : null}
    </SettingsPage>
  );
}
