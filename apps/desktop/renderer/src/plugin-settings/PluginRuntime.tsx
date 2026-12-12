import { useSettingsLeave } from '../ui/setting-drafts';
import { useState } from 'react';
import type { HookEntryView, McpServerView } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import type { SettingsSection } from '../app-shell-types';
import { HookInvocations } from '../hook-settings/HookInvocations';
import { hookEventLabel, hookMark } from '../hook-settings/hook-labels';
import { mcpMark } from '../mcp-settings/mcp-labels';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { Mark, type StateMark } from '../ui/Mark';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

// Nothing here is switched, so a stopped one says so in words.
const OFF: StateMark = { label: '已停用' };

/**
 * How what a plugin brings is running: each of its MCP servers with its state, running instances
 * and latest error, and each of its Hooks with its state and its recent calls.
 */
export function PluginRuntime({
  servers,
  hooks,
  onOpenSection,
}: {
  servers: McpServerView[];
  hooks: HookEntryView[];
  onOpenSection?: ((section: SettingsSection) => void) | undefined;
}) {
  const leave = useSettingsLeave();
  // The Hook whose calls are shown; they are read only then.
  const [opened, setOpened] = useState<string>();
  if (!servers.length && !hooks.length) return null;
  return (
    <section aria-label="运行情况">
      <GroupName name="运行情况">
        {servers.length && onOpenSection ? (
          <Stone label="在 MCP 页查看" onClick={() => leave(() => onOpenSection('mcp'))}>
            <ToolIcon name="external-link" size={16} />
          </Stone>
        ) : null}
      </GroupName>
      <Items>
        {servers.map((server) => (
          <Item
            code
            key={server.config.id}
            name={server.config.display_name}
            tags={
              <>
                {server.running_instances ? (
                  <span className="tag">运行中 {server.running_instances}</span>
                ) : null}
                <Mark mark={server.state === 'disabled' ? OFF : mcpMark(server)} />
              </>
            }
            value={server.config.id}
          >
            {server.last_error ? <p role="alert">最近的错误：{server.last_error}</p> : null}
          </Item>
        ))}
        {hooks.map((hook) => {
          const name = hook.definition?.name ?? hook.path;
          const open = opened === hook.path;
          return (
            <Item
              key={hook.path}
              name={name}
              tags={<Mark mark={hook.state === 'disabled' ? OFF : hookMark(hook.state)} />}
              value={hook.definition?.events.map(hookEventLabel).join('、') ?? ''}
              actions={
                <Stone
                  aria-expanded={open}
                  label={`${name} 的最近调用`}
                  tip="最近调用"
                  onClick={() => setOpened(open ? undefined : hook.path)}
                >
                  <AppIcon name="activity" />
                </Stone>
              }
            >
              {hook.problems.length || open ? (
                <>
                  {hook.problems.length ? <p role="alert">{hook.problems.join('；')}</p> : null}
                  {open ? <HookInvocations path={hook.path} name={name} /> : null}
                </>
              ) : null}
            </Item>
          );
        })}
      </Items>
    </section>
  );
}
