import type { MutableRefObject, Ref } from 'react';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { FormRow } from '../ui/FormRow';
import { Segmented } from '../ui/Segmented';
import { Stone } from '../ui/Stone';
import { McpSecretInput, type McpSecretInputHandle } from './McpSecretInput';
import type { HttpMode, SecretRow } from './mcp-sign-in-config';

/** How an HTTP server signs in, and what the chosen way needs. */
export function HttpSignIn({
  mode,
  onMode,
  header,
  onHeader,
  clientId,
  onClientId,
  scopes,
  onScopes,
  saved,
  secret,
  disabled,
}: {
  mode: HttpMode;
  onMode: (mode: HttpMode) => void;
  header: string;
  onHeader: (header: string) => void;
  clientId: string;
  onClientId: (clientId: string) => void;
  scopes: string;
  onScopes: (scopes: string) => void;
  saved: boolean;
  secret: Ref<McpSecretInputHandle>;
  disabled: boolean;
}) {
  return (
    <>
      <FormRow plain wide name="认证">
        <Segmented<HttpMode>
          label="认证"
          options={[
            ['none', '不需要'],
            ['bearer', 'Bearer'],
            ['header', '请求头'],
            ['oauth', 'OAuth'],
          ]}
          value={mode}
          onChange={onMode}
        />
      </FormRow>
      {mode === 'header' ? (
        <FormRow hint="放密钥的请求头" name="请求头名">
          <input
            className="small-field"
            placeholder="X-Api-Key"
            value={header}
            onChange={(event) => onHeader(event.target.value)}
          />
        </FormRow>
      ) : null}
      {mode === 'bearer' || mode === 'header' ? (
        <FormRow name="密钥" wide={mode === 'bearer'}>
          <McpSecretInput ref={secret} disabled={disabled} label="密钥" saved={saved} />
        </FormRow>
      ) : null}
      {mode === 'oauth' ? (
        <>
          <FormRow hint="保存并信任后，在浏览器中登录" name="客户端 ID">
            <input
              className="small-field"
              placeholder="留空自动注册"
              value={clientId}
              onChange={(event) => onClientId(event.target.value)}
            />
          </FormRow>
          <FormRow hint="用空格分隔" name="权限">
            <input
              className="small-field"
              placeholder="留空按服务器的要求"
              value={scopes}
              onChange={(event) => onScopes(event.target.value)}
            />
          </FormRow>
        </>
      ) : null}
    </>
  );
}

/** A program's secret environment variables: names here, values only in the secret channel. */
export function SecretEnvironment({
  rows,
  onRows,
  inputs,
  disabled,
}: {
  rows: SecretRow[];
  onRows: (rows: SecretRow[]) => void;
  inputs: MutableRefObject<Map<number, McpSecretInputHandle | null>>;
  disabled: boolean;
}) {
  const next = rows.reduce((max, row) => Math.max(max, row.key + 1), 0);
  return (
    <>
      <FormRow plain wide hint="值只保存在 Windows 凭据管理器，启动时交给程序" name="密钥变量">
        <Stone
          disabled={disabled || rows.length >= 8}
          label="添加密钥变量"
          tip="添加"
          onClick={() => onRows([...rows, { key: next, name: '', secretId: undefined }])}
        >
          <AppIcon name="plus" />
        </Stone>
      </FormRow>
      {rows.map((row) => {
        const name = row.name.trim() || '这个变量';
        return (
          <div className="secret-variable is-wide" key={row.key}>
            <input
              aria-label="变量名"
              className="small-field"
              placeholder="GITHUB_TOKEN"
              value={row.name}
              onChange={(event) =>
                onRows(
                  rows.map((r) => (r.key === row.key ? { ...r, name: event.target.value } : r)),
                )
              }
            />
            <McpSecretInput
              ref={(handle) => {
                inputs.current.set(row.key, handle);
              }}
              disabled={disabled}
              label={`${name}的值`}
              saved={row.secretId !== undefined}
            />
            <Stone
              disabled={disabled}
              label={`移除${/^[!-~]/u.test(name) ? ' ' : ''}${name}`}
              tip="移除"
              onClick={() => onRows(rows.filter((r) => r.key !== row.key))}
            >
              <ToolIcon name="trash" size={16} />
            </Stone>
          </div>
        );
      })}
    </>
  );
}
