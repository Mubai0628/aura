import type { McpServerView } from '@aura/contracts/generated';
import { useState, type ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Facts } from '../ui/Mark';
import type { Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';
import { McpPluginSecrets } from './McpPluginSecrets';
import { McpServerPanel } from './McpServerPanel';
import { McpSignInRow } from './McpSignInRow';
import {
  authSummary,
  mcpNeedsTrust,
  mcpStateLabel,
  transportSummary,
  trustSummary,
} from './mcp-labels';

export type McpChange = 'enable' | 'disable' | 'untrust' | 'remove' | 'restore';

/** One server: how it connects, trusting it, its sign-in and its tools. */
export function McpDialog({
  server,
  busy,
  said,
  link,
  refreshed,
  form,
  onTrust,
  onChange,
  onTest,
  onEdit,
  onSignIn,
  onSignOut,
  onSecretSaved,
  onClose,
}: {
  server: McpServerView;
  busy: string | undefined;
  said: Notice | undefined;
  link: string | undefined;
  refreshed: number;
  /** The form stands in place of the server while it is being changed. */
  form: ReactNode;
  onTrust: () => void;
  onChange: (action: McpChange) => void;
  onTest: () => void;
  onEdit: () => void;
  onSignIn: () => void;
  onSignOut: () => void;
  onSecretSaved: (text: string, alert: boolean) => void;
  onClose: () => void;
}) {
  const [asking, setAsking] = useState(false);
  const { config } = server;
  const name = config.display_name;
  const locked = busy !== undefined;
  // A plugin's server is trusted and removed with its plugin.
  const plugin = server.plugin ?? undefined;
  return (
    <SmallDialog
      named
      className="mcp-dialog"
      title={name}
      said={said}
      actions={
        form ? null : (
          <>
            {server.state === 'ready' || server.state === 'failed' ? (
              <Stone
                busy={busy === `refresh:${config.id}`}
                disabled={locked}
                label="测试连接"
                side="below"
                onClick={onTest}
              >
                <AppIcon name="bolt" />
              </Stone>
            ) : null}
            <Stone disabled={locked} label="编辑" side="below" onClick={onEdit}>
              <ToolIcon name="pencil" size={16} />
            </Stone>
            {plugin && server.plugin_changed ? (
              <Stone
                disabled={locked}
                label="恢复插件默认"
                side="below"
                onClick={() => onChange('restore')}
              >
                <ToolIcon name="undo-2" size={16} />
              </Stone>
            ) : null}
            {config.trusted_fingerprint && !plugin ? (
              <Stone
                disabled={locked}
                label="撤销信任"
                side="below"
                onClick={() => onChange('untrust')}
              >
                <ToolIcon name="circle-slash" size={16} />
              </Stone>
            ) : null}
            {plugin ? null : (
              <Stone
                disabled={locked}
                label={`移除 ${name}`}
                side="below"
                tip="移除"
                tone="danger"
                onClick={() => setAsking(true)}
              >
                <ToolIcon name="trash" size={16} />
              </Stone>
            )}
          </>
        )
      }
      ask={
        <Ask
          busy={locked}
          question={`移除 ${name}？程序文件不会被删除`}
          yes="移除"
          onNo={() => setAsking(false)}
          onYes={() => {
            setAsking(false);
            onChange('remove');
          }}
        />
      }
      asking={asking}
      onClose={onClose}
    >
      {form || (
        <>
          <Problems server={server} />
          <Facts
            facts={[
              ['状态', mcpStateLabel(server)],
              ['ID', <code key="id">{config.id}</code>],
              ['插件', plugin && (server.plugin_changed ? `${plugin}（已修改）` : plugin)],
              [
                config.transport.type === 'stdio' ? '命令' : '地址',
                <code key="target">{transportSummary(config)}</code>,
              ],
            ]}
          />
          <McpSignInRow
            server={server}
            link={link}
            locked={locked}
            onSignIn={onSignIn}
            onSignOut={onSignOut}
          />
          {plugin ? (
            <McpPluginSecrets server={server} locked={locked} onSaved={onSecretSaved} />
          ) : null}
          {mcpNeedsTrust(server) && server.fingerprint ? (
            <Trust busy={busy} server={server} onTrust={onTrust} />
          ) : null}
          <McpServerPanel server={server} refresh={refreshed} />
        </>
      )}
    </SmallDialog>
  );
}

/** What keeps a server from running: its configuration's problems, or why it did not start. */
export function Problems({ server }: { server: McpServerView }) {
  const failure = server.state === 'failed' ? server.last_error : undefined;
  return (
    <>
      {server.problems.length ? <p role="alert">{server.problems.join('；')}</p> : null}
      {failure ? <p role="alert">{failure}</p> : null}
    </>
  );
}

/** What trusting the server lets Aura run or connect to, and the button that does it. */
function Trust({
  server,
  busy,
  onTrust,
}: {
  server: McpServerView;
  busy: string | undefined;
  onTrust: () => void;
}) {
  const { config, resolved_command: command } = server;
  const { transport } = config;
  const program = transport.type === 'stdio';
  return (
    <section aria-label={`信任 ${config.display_name}`}>
      <pre className="code-block">
        {command
          ? [
              command.path,
              `SHA-256 ${command.sha256}`,
              `参数：${program ? (transport.arguments ?? []).join(' ') : ''}`,
              authSummary(config),
            ]
              .filter((line) => line !== undefined)
              .join('\n')
          : trustSummary(config)}
      </pre>
      <div className="trust-line" role="note">
        <p>
          {program
            ? '信任后 Aura 会以你的身份运行它，它能做你能做的事；只信任你了解的服务器。'
            : `信任后 Aura 会连接它，工具调用的参数会发到这个地址${
                transport.auth?.type === 'oauth' ? '，还要在浏览器中登录' : ''
              }；只信任你了解的服务器。`}
        </p>
        <button
          type="button"
          className="button is-primary"
          aria-busy={busy === `trust:${config.id}` ? true : undefined}
          disabled={busy !== undefined}
          onClick={onTrust}
        >
          {server.state === 'config_changed' ? '重新信任' : '信任并启用'}
        </button>
      </div>
    </section>
  );
}
