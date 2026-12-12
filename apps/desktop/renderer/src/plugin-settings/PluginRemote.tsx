import { usePendingSetting } from '../ui/setting-drafts';
import { useState } from 'react';
import type {
  PluginAllowedUser,
  PluginRemoteView,
  PluginScope,
  PluginView,
} from '@aura/contracts/generated';
import { restartTime } from '../agent-session/turn-continuation';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { SwitchRow } from '../ui/SettingRow';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { useWorkspaceSessions } from '../workspace-session-store';
import { listedWorkspaces, worktreeParents } from '../worktree-links';
import type { PluginChange } from './PluginDialog';
import { PLATFORM_LABELS } from './plugin-labels';

const toggled = <T,>(list: readonly T[] | undefined, value: T, on: boolean): T[] => {
  const rest = (list ?? []).filter((item) => item !== value);
  return on ? [...rest, value] : rest;
};

const sameScope = (left: PluginScope, right: PluginScope) => {
  const key = (scope: PluginScope) =>
    JSON.stringify([[...(scope.workspaces ?? [])].sort(), [...(scope.sessions ?? [])].sort()]);
  return key(left) === key(right);
};

const listed = (allowed: readonly PluginAllowedUser[], channel: string, id: string) =>
  allowed.some((user) => user.channel === channel && user.id === id);

interface RemoteProps {
  plugin: PluginView;
  busy: boolean;
  onConfigure: (change: PluginChange, done: string) => Promise<boolean>;
}

/**
 * What the plugin's background service may reach: the conversations in its scope, who on each
 * of its channels may write to Aura, who wrote without being on the list, and remote approval.
 */
export function PluginRemote(props: RemoteProps) {
  const remote = props.plugin.remote;
  return remote ? <RemoteSettings {...props} remote={remote} /> : null;
}

function RemoteSettings({
  plugin,
  busy,
  onConfigure,
  remote,
}: RemoteProps & { remote: PluginRemoteView }) {
  const projection = useWorkspaceSessions().projection?.payload;
  const [scope, setScope] = useState<PluginScope>();
  const [adding, setAdding] = useState<Record<string, { id: string; name: string }>>({});
  const shown = scope ?? remote.scope;
  const saveScope = () => onConfigure({ scope: shown }, `已保存 ${plugin.name} 的会话范围`);
  usePendingSetting({
    name: '插件会话范围',
    busy,
    dirty: !!scope && !sameScope(scope, remote.scope),
    save: saveScope,
  });
  const allowed = remote.allowed ?? [];
  const channels = remote.channels ?? [];
  const sessions = (projection?.sessions ?? []).filter(
    (item) => item.state !== 'archived' && item.state !== 'subagent',
  );
  const workspaces = listedWorkspaces(
    (projection?.workspaces ?? []).filter((item) => item.state !== 'archived'),
    sessions,
    worktreeParents(projection),
  );
  const saveAllowed = (next: PluginAllowedUser[]) =>
    onConfigure({ allowed: next }, `已更新 ${plugin.name} 的白名单`);
  const channelTitle = (id: string) => channels.find((item) => item.id === id)?.title ?? id;
  return (
    <section aria-label="远程">
      <GroupName name="会话范围">
        <Stone
          disabled={busy || !scope || sameScope(scope, remote.scope)}
          label="保存会话范围"
          tip="保存"
          onClick={() => void saveScope()}
        >
          <AppIcon name="check" />
        </Stone>
      </GroupName>
      <ul className="plugin-scope">
        {workspaces.map((workspace) => {
          const whole = (shown.workspaces ?? []).includes(workspace.workspace_id);
          const own = sessions.filter((item) => item.workspace_id === workspace.workspace_id);
          return (
            <li key={workspace.workspace_id}>
              <label>
                <input
                  type="checkbox"
                  checked={whole}
                  disabled={busy}
                  onChange={(event) => {
                    const on = event.currentTarget.checked;
                    setScope({
                      ...shown,
                      workspaces: toggled(shown.workspaces, workspace.workspace_id, on),
                    });
                  }}
                />
                {workspace.display_name}
              </label>
              {own.length && !whole ? (
                <ul aria-label={`${workspace.display_name} 的会话`}>
                  {own.map((session) => (
                    <li key={session.session_id}>
                      <label>
                        <input
                          type="checkbox"
                          checked={(shown.sessions ?? []).includes(session.session_id)}
                          disabled={busy}
                          onChange={(event) => {
                            const on = event.currentTarget.checked;
                            setScope({
                              ...shown,
                              sessions: toggled(shown.sessions, session.session_id, on),
                            });
                          }}
                        />
                        {session.title}
                      </label>
                    </li>
                  ))}
                </ul>
              ) : null}
            </li>
          );
        })}
      </ul>
      {channels.map((channel) => {
        const draft = adding[channel.id] ?? { id: '', name: '' };
        const id = draft.id.trim();
        const setDraft = (next: { id: string; name: string }) =>
          setAdding((known) => ({ ...known, [channel.id]: next }));
        return (
          <div key={channel.id} role="group" aria-label={`${channel.title} 的白名单`}>
            <GroupName
              count={allowed.filter((user) => user.channel === channel.id).length}
              name={`${channel.title} · ${PLATFORM_LABELS[channel.platform]}`}
            />
            <Items>
              {allowed
                .filter((user) => user.channel === channel.id)
                .map((user) => (
                  <Item
                    code
                    key={user.id}
                    name={user.name || user.id}
                    value={user.name ? user.id : ''}
                    actions={
                      <Stone
                        disabled={busy}
                        label={`移除 ${user.name || user.id}`}
                        tip="移除"
                        onClick={() =>
                          saveAllowed(
                            allowed.filter(
                              (item) => item.channel !== channel.id || item.id !== user.id,
                            ),
                          )
                        }
                      >
                        <ToolIcon name="trash" size={16} />
                      </Stone>
                    }
                  />
                ))}
              <li>
                <div className="item">
                  <input
                    aria-label="用户编号"
                    className="line-field"
                    disabled={busy}
                    maxLength={128}
                    placeholder="用户编号"
                    type="text"
                    value={draft.id}
                    onChange={(event) => setDraft({ ...draft, id: event.currentTarget.value })}
                  />
                  <input
                    aria-label="名字"
                    className="line-field"
                    disabled={busy}
                    maxLength={64}
                    placeholder="名字"
                    type="text"
                    value={draft.name}
                    onChange={(event) => setDraft({ ...draft, name: event.currentTarget.value })}
                  />
                  <Stone
                    disabled={busy || !id || listed(allowed, channel.id, id)}
                    label="添加"
                    onClick={() => {
                      saveAllowed([
                        ...allowed,
                        { channel: channel.id, id, name: draft.name.trim() },
                      ]);
                      setDraft({ id: '', name: '' });
                    }}
                  >
                    <AppIcon name="plus" />
                  </Stone>
                </div>
              </li>
            </Items>
          </div>
        );
      })}
      {remote.unknown?.length ? (
        <div role="group" aria-label="不在名单里的用户">
          <GroupName count={remote.unknown.length} name="不在名单里的用户" />
          <Items>
            {remote.unknown.map((user) => (
              <Item
                key={`${user.channel}:${user.id}`}
                name={user.name || user.id}
                value={`${channelTitle(user.channel)} · ${
                  user.chat === 'group' ? '群聊' : '私聊'
                } · ${restartTime(user.at)}`}
                actions={
                  <Stone
                    disabled={busy || listed(allowed, user.channel, user.id)}
                    label={`把 ${user.name || user.id} 加入白名单`}
                    tip="加入白名单"
                    onClick={() =>
                      saveAllowed([
                        ...allowed,
                        { channel: user.channel, id: user.id, name: user.name ?? '' },
                      ])
                    }
                  >
                    <AppIcon name="plus" />
                  </Stone>
                }
              />
            ))}
          </Items>
        </div>
      ) : null}
      <SwitchRow
        checked={remote.remote_approval}
        disabled={busy}
        hint="白名单里的人可以在私聊里替你批准"
        label={`${plugin.name} 的远程批准`}
        name="远程批准"
        onChange={(on) =>
          onConfigure(
            { remote_approval: on },
            on ? `已开启 ${plugin.name} 的远程批准` : `已关闭 ${plugin.name} 的远程批准`,
          )
        }
      />
    </section>
  );
}
