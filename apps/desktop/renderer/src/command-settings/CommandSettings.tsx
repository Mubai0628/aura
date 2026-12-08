import { userMessage } from '../agent-session/user-message';
import { answerMissing, connectionCause, refusedAction } from '../agent-session/failure-text';
import { useEffect, useState } from 'react';
import type { CommandEntry, CommandSource, WorkspaceId } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { HintName } from '../ui/HintName';
import { Item } from '../ui/Items';
import { ListArea } from '../ui/ListArea';
import { PagedList } from '../ui/PagedList';
import { GroupName, SettingsPage } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { CommandDialog, CommandFormatDialog } from './CommandDialog';
import './command-settings.css';

/**
 * A command action (`what`, naming the command) that did not go through: one whose answer did not
 * come may have taken effect; otherwise why, and `rest`: what is in force and what to do.
 */
const commandFailure = (error: unknown, what: string, rest: string): string =>
  answerMissing(error)
    ? `没有等到 Aura Core 的答复（${connectionCause(error)}），${what} 可能已经生效；请刷新后核对。`
    : refusedAction(error, `${what} 没有完成`, rest);

interface Loaded {
  key: string;
  place: string;
  commands?: CommandEntry[];
  error?: string;
}

/** 设置 → 命令: the user's, the workspace's and the plugins' prompt commands, and the built-in ones. */
export function CommandSettings({
  coreReady,
  workspaceId,
}: {
  coreReady: boolean;
  workspaceId?: WorkspaceId | undefined;
}) {
  const [loaded, setLoaded] = useState<Loaded>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string>();
  const [notice, setNotice] = useState<{ alert: boolean; text: string }>();
  const [opened, setOpened] = useState<string>();
  const [format, setFormat] = useState(false);
  const place = workspaceId ?? '-';
  const key = `${place}:${reload}`;
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void window.aura.v1
      .listCommands({ workspace_id: workspaceId ?? null })
      .then((result) => {
        if (live)
          setLoaded(
            result.ok
              ? { key, place, commands: result.value.commands }
              : { key, place, error: userMessage(result.error, '命令列表读取失败，请重试。') },
          );
      })
      .catch((reason: unknown) => {
        if (live)
          setLoaded({ key, place, error: userMessage(reason, '命令列表读取失败，请重试。') });
      });
    return () => {
      live = false;
    };
  }, [coreReady, workspaceId, key, place]);
  const current = loaded?.key === key ? loaded : undefined;
  // What was read stays in sight while it is read again.
  const commands = (loaded?.place === place ? loaded.commands : undefined) ?? [];
  const id = (command: CommandEntry) => `${command.source}:${command.name}`;

  async function act(
    label: string,
    work: () => Promise<{ ok: boolean; error?: { message: string } }>,
    done: string,
    failed: (error: unknown) => string,
  ) {
    if (busy) return;
    setBusy(label);
    setNotice(undefined);
    try {
      const result = await work();
      setNotice(
        result.ok ? { alert: false, text: done } : { alert: true, text: failed(result.error) },
      );
      if (result.ok) setReload((value) => value + 1);
    } catch (reason) {
      setNotice({ alert: true, text: failed(reason) });
    } finally {
      setBusy(undefined);
    }
  }
  const toggle = (command: CommandEntry) =>
    act(
      id(command),
      () =>
        window.aura.v1.setCommandEnabled({
          workspace_id: workspaceId ?? null,
          name: command.name,
          source: command.source,
          enabled: !command.enabled,
        }),
      command.enabled ? `已停用 /${command.name}` : `已启用 /${command.name}`,
      (error) =>
        commandFailure(
          error,
          `${command.enabled ? '停用' : '启用'} /${command.name}`,
          `命令仍${command.enabled ? '在启用' : '是停用的'}；请刷新后再试。`,
        ),
    );
  const open = (source: CommandSource, name: string | null) =>
    act(
      `open:${source}:${name ?? ''}`,
      async () => {
        const result = await window.aura.v1.openCommandDirectory({
          workspace_id: workspaceId ?? null,
          source,
          name,
        });
        return result.ok && !result.value.completed
          ? { ok: false, error: { message: result.value.message } }
          : result;
      },
      '已打开目录',
      (error) => userMessage(error, '打开目录没有完成；请稍后再试。'),
    );
  const remove = (command: CommandEntry) =>
    act(
      id(command),
      () =>
        window.aura.v1.deleteCommand({
          workspace_id: workspaceId ?? null,
          name: command.name,
          revision: command.revision ?? '',
        }),
      `已删除 /${command.name}`,
      (error) => commandFailure(error, `删除 /${command.name}`, '命令还在；请刷新后再试。'),
    );

  const own = commands.filter((command) => command.source !== 'builtin');
  const builtin = commands.filter((command) => command.source === 'builtin');
  // A command that leaves the list takes its dialog with it.
  const shown = own.find((command) => id(command) === opened);
  const row = (command: CommandEntry) => (
    <Item
      key={id(command)}
      about={command.description || undefined}
      label={`/${command.name}`}
      lead={
        <ToggleSwitch
          checked={command.enabled && command.issue == null}
          disabled={busy !== undefined || command.issue != null}
          label={`启用 /${command.name}`}
          onCheckedChange={() => void toggle(command)}
        />
      }
      name={`/${command.name}`}
      value={command.title}
      tags={
        <>
          {command.issue ? (
            <span className="tag" data-tone="warning" title={command.issue}>
              未提供
            </span>
          ) : null}
          {command.plugin ? <span className="tag">插件 {command.plugin}</span> : null}
          {command.source === 'workspace' ? <span className="tag">工作区</span> : null}
        </>
      }
      actions={
        <Stone
          label={`查看 /${command.name}`}
          tip="查看"
          onClick={() => {
            setNotice(undefined);
            setOpened(id(command));
          }}
        >
          <AppIcon name="settings" />
        </Stone>
      }
    />
  );
  return (
    <SettingsPage
      said={shown ? undefined : notice}
      title="命令"
      actions={
        <>
          <Stone
            disabled={busy !== undefined}
            label="我的命令目录"
            onClick={() => void open('user', null)}
          >
            <ToolIcon name="folder-open" size={16} />
          </Stone>
          {workspaceId ? (
            <Stone
              disabled={busy !== undefined}
              label="工作区命令目录"
              onClick={() => void open('workspace', null)}
            >
              <AppIcon name="workspace" />
            </Stone>
          ) : null}
          <Stone label="命令文件格式" onClick={() => setFormat(true)}>
            <AppIcon name="help" />
          </Stone>
          <Stone label="刷新" onClick={() => setReload((value) => value + 1)}>
            <AppIcon name="refresh" />
          </Stone>
        </>
      }
    >
      <ListArea
        coreReady={coreReady}
        empty={own.length === 0}
        error={current?.error}
        noun="命令"
        read={loaded?.place === place}
        onRetry={() => setReload((value) => value + 1)}
      >
        <PagedList className="items" items={own} label="我的命令" row={row} />
      </ListArea>
      {builtin.length ? (
        <>
          <GroupName count={builtin.length} name="内置" />
          <ul aria-label="内置命令" className="row-columns builtin-commands">
            {builtin.map((command) => (
              <li className="setting-row" key={id(command)}>
                <code>/{command.name}</code>
                <HintName name={command.title} hint={command.description || undefined} />
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {shown ? (
        <CommandDialog
          key={id(shown)}
          busy={busy !== undefined}
          command={shown}
          said={notice}
          onClose={() => setOpened(undefined)}
          onOpenFolder={() => void open(shown.source, shown.name)}
          onRemove={() => void remove(shown)}
        />
      ) : null}
      {format ? <CommandFormatDialog onClose={() => setFormat(false)} /> : null}
    </SettingsPage>
  );
}
