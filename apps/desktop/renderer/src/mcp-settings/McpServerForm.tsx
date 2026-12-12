import { usePendingSetting, useSettingsLeave } from '../ui/setting-drafts';
import { useRef, useState } from 'react';
import type { McpPreview, McpRegistryView, McpServerConfig } from '@aura/contracts/generated';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { FormRow, FormRows } from '../ui/FormRow';
import { Segmented } from '../ui/Segmented';
import { Stone } from '../ui/Stone';
import { formatPairs, parsePairs } from './mcp-labels';
import type { McpSecretInputHandle } from './McpSecretInput';
import { HttpSignIn, SecretEnvironment } from './McpSignIn';
import {
  httpAuth,
  initialClientId,
  initialHeader,
  initialMode,
  initialRows,
  initialScopes,
  oauthAuth,
  savedAuthSecret,
  SecretNotSaved,
  secretEnvironment,
  writeSecret,
} from './mcp-sign-in-config';
import { checkFailure, secretNotSaved } from './mcp-failure-words';

type Kind = 'stdio' | 'http';

/**
 * A save that stopped before its answer: a secret Core did not take says what was not saved; a
 * secret the user did not fill in is asked for; anything else is not confirmed either way.
 */
const saveFailure = (reason: unknown): string =>
  reason instanceof SecretNotSaved
    ? secretNotSaved(reason.label, reason.failure)
    : userMessage(reason, '服务器设置是否已保存没有确认；请刷新后核对。');

/** Add or change one server. Saving never trusts or switches it on; that is a separate step. */
export function McpServerForm({
  initial,
  revision,
  onSaved,
  onCancel,
}: {
  initial?: McpServerConfig | undefined;
  revision: number;
  onSaved: (registry: McpRegistryView, id: string) => void;
  /** Back to the server that is being changed. */
  onCancel?: (() => void) | undefined;
}) {
  const stdio = initial?.transport.type === 'stdio' ? initial.transport : undefined;
  const http = initial?.transport.type === 'http' ? initial.transport : undefined;
  const [id, setId] = useState(initial?.id ?? '');
  const [displayName, setDisplayName] = useState(initial?.display_name ?? '');
  const [kind, setKind] = useState<Kind>(http ? 'http' : 'stdio');
  const [command, setCommand] = useState(stdio?.command ?? '');
  const [args, setArgs] = useState((stdio?.arguments ?? []).join('\n'));
  const [directory, setDirectory] = useState(stdio?.working_directory ?? '');
  const [environment, setEnvironment] = useState(formatPairs(stdio?.environment, '='));
  const [url, setUrl] = useState(http?.url ?? '');
  const [headers, setHeaders] = useState(formatPairs(http?.headers, ':'));
  const [startup, setStartup] = useState(String((initial?.startup_timeout_ms ?? 30_000) / 1000));
  const [call, setCall] = useState(String((initial?.call_timeout_ms ?? 120_000) / 1000));
  const [mode, setMode] = useState(initialMode(initial));
  const [authHeader, setAuthHeader] = useState(initialHeader(initial));
  const [clientId, setClientId] = useState(initialClientId(initial));
  const [scopes, setScopes] = useState(initialScopes(initial));
  // A secret written in an earlier attempt is kept, so retrying never writes another one.
  const [authSecretId, setAuthSecretId] = useState(savedAuthSecret(initial));
  const authSecret = useRef<McpSecretInputHandle>(null);
  const [secretRows, setSecretRows] = useState(initialRows(initial));
  const secretInputs = useRef(new Map<number, McpSecretInputHandle | null>());
  const [preview, setPreview] = useState<McpPreview>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);

  const leave = useSettingsLeave();
  const fields = [
    id,
    displayName,
    kind,
    command,
    args,
    directory,
    environment,
    url,
    headers,
    startup,
    call,
    mode,
    authHeader,
    clientId,
    scopes,
    authSecretId,
    secretRows,
  ];
  const [original] = useState(fields);
  const config = (authId = authSecretId, rows = secretRows): McpServerConfig => ({
    id: id.trim(),
    display_name: displayName.trim() || id.trim(),
    transport:
      kind === 'stdio'
        ? {
            type: 'stdio',
            command: command.trim(),
            arguments: args
              .split(/\r?\n/u)
              .map((line) => line.trim())
              .filter(Boolean),
            working_directory: directory.trim() || null,
            environment: parsePairs(environment, '='),
            ...(rows.length ? { secret_environment: secretEnvironment(rows) } : {}),
          }
        : {
            type: 'http',
            url: url.trim(),
            headers: parsePairs(headers, ':'),
            ...(mode === 'none'
              ? {}
              : {
                  auth:
                    mode === 'oauth'
                      ? oauthAuth(clientId, scopes)
                      : httpAuth(mode, authHeader, authId),
                }),
          },
    enabled: initial?.enabled ?? false,
    trusted_fingerprint: initial?.trusted_fingerprint ?? null,
    startup_timeout_ms: Math.round(Number(startup) * 1000),
    call_timeout_ms: Math.round(Number(call) * 1000),
    available_for_subagents: initial?.available_for_subagents ?? false,
  });

  async function work(action: () => Promise<void | boolean>, failed: (reason: unknown) => string) {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      return await action();
    } catch (reason) {
      setError(failed(reason));
    } finally {
      setBusy(false);
    }
  }
  const check = () =>
    work(async () => {
      const result = await window.aura.v1.previewMcpServer({ server: config() });
      if (result.ok) setPreview(result.value);
      else setError(checkFailure(result.error));
    }, checkFailure);
  const save = () =>
    work(async () => {
      // Secrets go first, each on the secret channel; the configuration names their IDs.
      const serverId = id.trim();
      let authId = authSecretId;
      if (kind === 'http' && (mode === 'bearer' || mode === 'header')) {
        authId = await writeSecret(serverId, authSecret.current, authSecretId, '认证密钥');
        setAuthSecretId(authId);
      }
      let rows = secretRows;
      if (kind === 'stdio') {
        rows = [];
        for (const row of secretRows) {
          const label = `环境变量 ${row.name.trim() || '（未命名）'} 的值`;
          const input = secretInputs.current.get(row.key);
          rows.push({ ...row, secretId: await writeSecret(serverId, input, row.secretId, label) });
        }
        setSecretRows(rows);
      }
      const server = config(authId, rows);
      const result = await window.aura.v1.saveMcpServer({
        server,
        replaces: initial?.id ?? null,
        expected_revision: revision,
      });
      if (result.ok) {
        onSaved(result.value, server.id);
        return true;
      }
      setError(userMessage(result.error, '服务器没有保存；请核对填写的内容后重试。'));
      return false;
    }, saveFailure);
  usePendingSetting({
    name: 'MCP 服务器',
    busy,
    dirty: () =>
      fields.some((v, i) => v !== original[i]) ||
      !!authSecret.current?.hasDraft() ||
      [...secretInputs.current.values()].some((input) => input?.hasDraft()),
    save: async () => (await save()) === true,
  });

  return (
    <form
      aria-label={initial ? `编辑 ${initial.display_name}` : '添加 MCP 服务器'}
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <FormRows>
        <FormRow hint="小写字母、数字和 -，保存后不能改" name="ID">
          <input
            className="small-field"
            disabled={initial !== undefined}
            placeholder="files"
            title="小写字母、数字和 -，保存后不能改"
            value={id}
            onChange={(event) => setId(event.target.value)}
          />
        </FormRow>
        <FormRow name="显示名">
          <input
            className="small-field"
            value={displayName}
            onChange={(event) => setDisplayName(event.target.value)}
          />
        </FormRow>
        <FormRow plain wide name="连接方式">
          <Segmented<Kind>
            label="连接方式"
            options={[
              ['stdio', '本机程序'],
              ['http', 'HTTP'],
            ]}
            value={kind}
            onChange={setKind}
          />
        </FormRow>
        {kind === 'stdio' ? (
          <>
            <FormRow wide name="命令">
              <input
                className="small-field"
                placeholder="C:\Tools\server.exe 或 npx"
                value={command}
                onChange={(event) => setCommand(event.target.value)}
              />
            </FormRow>
            <FormRow wide name="参数">
              <textarea
                placeholder="每行一个"
                rows={2}
                value={args}
                onChange={(event) => setArgs(event.target.value)}
              />
            </FormRow>
            <FormRow wide name="工作目录">
              <input
                className="small-field"
                placeholder="可选"
                value={directory}
                onChange={(event) => setDirectory(event.target.value)}
              />
            </FormRow>
            <FormRow wide name="环境变量">
              <textarea
                placeholder="每行 名字=值，不要写密钥"
                rows={2}
                value={environment}
                onChange={(event) => setEnvironment(event.target.value)}
              />
            </FormRow>
            <SecretEnvironment
              rows={secretRows}
              onRows={setSecretRows}
              inputs={secretInputs}
              disabled={busy}
            />
          </>
        ) : (
          <>
            <FormRow wide hint="公网地址要用 https；本机或局域网写 IP 或 localhost" name="地址">
              <input
                className="small-field"
                placeholder="https://example.com/mcp"
                title="公网地址要用 https；本机或局域网写 IP 或 localhost"
                value={url}
                onChange={(event) => setUrl(event.target.value)}
              />
            </FormRow>
            <FormRow wide name="请求头">
              <textarea
                aria-label="请求头"
                placeholder="每行 名字: 值，不要写密钥"
                rows={2}
                value={headers}
                onChange={(event) => setHeaders(event.target.value)}
              />
            </FormRow>
            <HttpSignIn
              mode={mode}
              onMode={setMode}
              header={authHeader}
              onHeader={setAuthHeader}
              clientId={clientId}
              onClientId={setClientId}
              scopes={scopes}
              onScopes={setScopes}
              saved={authSecretId !== undefined}
              secret={authSecret}
              disabled={busy}
            />
          </>
        )}
      </FormRows>
      {preview ? (
        <div aria-label="检查结果" className="mcp-check" role="status">
          {preview.problems.length ? (
            preview.problems.map((problem) => (
              <p className="is-danger" key={problem}>
                {problem}
              </p>
            ))
          ) : (
            <p>可以使用</p>
          )}
          {preview.resolved_command ? (
            <p>
              将运行 <code>{preview.resolved_command.path}</code>
            </p>
          ) : preview.problems.length === 0 && kind === 'http' ? (
            <p>
              将连接 <code>{url.trim()}</code>
            </p>
          ) : null}
        </div>
      ) : null}
      {error ? (
        <p className="field-validation-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="setting-row mcp-form-end">
        <label>
          启动时限
          <input
            className="small-field is-number"
            aria-label="启动时限"
            inputMode="numeric"
            value={startup}
            onChange={(event) => setStartup(event.target.value)}
          />
          秒
        </label>
        <label>
          调用时限
          <input
            className="small-field is-number"
            aria-label="调用时限"
            inputMode="numeric"
            value={call}
            onChange={(event) => setCall(event.target.value)}
          />
          秒
        </label>
        <Stone busy={busy} disabled={busy} label="检查" onClick={() => void check()}>
          <AppIcon name="bolt" />
        </Stone>
        {onCancel ? (
          <Stone disabled={busy} label="取消" onClick={() => leave(onCancel)}>
            <AppIcon name="arrow-left" />
          </Stone>
        ) : null}
        <Stone submit disabled={busy} label="保存" tone="ink">
          <AppIcon name="check" />
        </Stone>
      </div>
    </form>
  );
}
