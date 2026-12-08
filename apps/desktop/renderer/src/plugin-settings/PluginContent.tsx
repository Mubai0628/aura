import type { PluginPreview, PluginServerItem } from '@aura/contracts/generated';
import type { ReactNode } from 'react';
import { hookEventLabel } from '../hook-settings/hook-labels';
import { Item, Items } from '../ui/Items';
import { GroupName } from '../ui/SettingsPage';
import {
  bytesLabel,
  CAPABILITY_LABELS,
  PLATFORM_LABELS,
  serverTargetLabel,
  signInLabel,
} from './plugin-labels';

/**
 * Everything a plugin (or its waiting update) brings, which is what trusting it trusts. What runs
 * or is connected to is never cut short.
 */
export function PluginContent({
  preview,
  busy,
  onTrust,
}: {
  preview: PluginPreview;
  busy: boolean;
  onTrust?: (() => void) | undefined;
}) {
  const { plugin, panel, service, theme } = preview;
  const capabilities = preview.capabilities ?? [];
  const channels = preview.channels ?? [];
  const options = preview.options ?? [];
  const bytes = preview.files.reduce((sum, file) => sum + file.bytes, 0);
  return (
    <div
      aria-label={preview.pending ? `${plugin.name} 的新版本的内容` : `${plugin.name} 的内容`}
      role="region"
    >
      {preview.skills.length ? (
        <Part name="Skill">
          {preview.skills.map((skill) => (
            <Item
              key={skill.relative}
              name={skill.name ?? skill.relative}
              value={skill.description ?? ''}
            >
              {problems(skill.problems)}
            </Item>
          ))}
        </Part>
      ) : null}
      {preview.commands.length ? (
        <Part name="命令">
          {preview.commands.map((command) => (
            <Item key={command.name} name={`/${command.name}`} value={command.description ?? ''}>
              {command.problem || command.warnings.length ? (
                <>
                  {command.problem ? <p role="alert">{command.problem}</p> : null}
                  {command.warnings.length ? <p>{command.warnings.join('；')}</p> : null}
                </>
              ) : null}
            </Item>
          ))}
        </Part>
      ) : null}
      {preview.servers.length ? (
        <Part name="MCP 服务器">
          {preview.servers.map((server) => (
            <Server key={server.id} server={server} />
          ))}
        </Part>
      ) : null}
      {preview.hooks.length ? (
        <Part name="Hook">
          {preview.hooks.map((hook) => (
            <Item
              key={hook.folder}
              name={hook.definition?.name ?? hook.folder}
              tags={
                hook.definition?.kind === 'security' ? (
                  <span className="tag" title="失败时阻止">
                    安全
                  </span>
                ) : null
              }
              value={hook.definition?.events.map(hookEventLabel).join('、') ?? ''}
            >
              {problems(hook.problems)}
            </Item>
          ))}
        </Part>
      ) : null}
      {capabilities.length ? (
        <Part name="会话能力">
          {capabilities.map((capability) => (
            <Item
              key={capability}
              name={<code>{capability}</code>}
              value={CAPABILITY_LABELS[capability]}
            />
          ))}
        </Part>
      ) : null}
      {panel ? (
        <Part name="面板">
          <Item code name={panel.panel.title} value={panel.panel.entry}>
            <p>
              {panel.panel.network.length ? `可连接 ${panel.panel.network.join('、')}` : '不联网'}
            </p>
            {problems(panel.problems)}
          </Item>
        </Part>
      ) : null}
      {service ? (
        <Part name="后台服务">
          <Item name="运行">
            <p className="plugin-mono">
              {[service.service.command, ...service.service.arguments].join(' ')}
            </p>
            {service.service.network.length ? (
              <p>声明连接 {service.service.network.join('、')}</p>
            ) : null}
            {problems(service.problems)}
          </Item>
        </Part>
      ) : null}
      {channels.length ? (
        <Part name="渠道">
          {channels.map((channel) => (
            <Item
              code
              key={channel.id}
              name={channel.title}
              tags={<span className="tag">{PLATFORM_LABELS[channel.platform]}</span>}
              value={channel.id}
            />
          ))}
        </Part>
      ) : null}
      {theme ? (
        <Part name="主题">
          <Item code name={theme.title ?? '主题'} value="theme.toml">
            {problems(theme.problems)}
          </Item>
        </Part>
      ) : null}
      {options.length ? (
        <Part name="插件设置">
          {options.map((option) => (
            <Item
              key={option.key}
              about={option.key}
              name={option.title}
              tags={
                <>
                  {option.kind === 'secret' ? <span className="tag">保密</span> : null}
                  {option.required ? <span className="tag">必填</span> : null}
                </>
              }
              value={option.description ?? ''}
            />
          ))}
        </Part>
      ) : null}
      <details className="file-list">
        <summary>
          文件 {preview.files.length} · {bytesLabel(bytes)}
        </summary>
        <ul>
          {preview.files.map((file) => (
            <li key={file.path}>
              <code>{file.path}</code>
              <span>{bytesLabel(file.bytes)}</span>
            </li>
          ))}
        </ul>
      </details>
      {onTrust ? (
        <div className="trust-line" role="note">
          <p>插件里的程序以你的身份运行，能做你能做的事；只信任你了解的插件。</p>
          <button type="button" className="button is-primary" disabled={busy} onClick={onTrust}>
            {preview.pending ? '信任并更新' : '信任并启用'}
          </button>
        </div>
      ) : null}
    </div>
  );
}

const problems = (found: readonly string[]) =>
  found.length ? <p role="alert">{found.join('；')}</p> : null;

/** One kind of thing the plugin brings. */
function Part({ name, children }: { name: string; children: ReactNode }) {
  return (
    <section aria-label={name}>
      <GroupName name={name} />
      <Items>{children}</Items>
    </section>
  );
}

function Server({ server }: { server: PluginServerItem }) {
  const signIn = signInLabel(server);
  return (
    <Item code name={server.display_name} value={server.id}>
      <p className="plugin-mono">{serverTargetLabel(server)}</p>
      {signIn ? <p>{signIn}</p> : null}
      {problems(server.problems)}
    </Item>
  );
}
