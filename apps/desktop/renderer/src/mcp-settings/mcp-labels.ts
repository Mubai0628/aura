import type { McpServerConfig, McpServerState, McpServerView } from '@aura/contracts/generated';
import type { StateMark } from '../ui/Mark';

export const mcpStateLabel = (server: McpServerView): string => {
  const state: McpServerState = server.state;
  switch (state) {
    case 'ready':
      return server.tool_count == null ? '可用' : `可用 · ${server.tool_count} 个工具`;
    case 'disabled':
      return '已停用';
    case 'not_trusted':
      return '未信任，不会启动';
    case 'config_changed':
      return '配置已变化，需要重新信任';
    case 'invalid':
      return '配置有问题';
    case 'starting':
      return '正在启动并列出工具…';
    case 'failed':
      return '启动失败';
    case 'sign_in_required':
      return '需要登录';
  }
};

/** A server's state in its line, when its switch does not say it. */
export const mcpMark = (server: McpServerView): StateMark | undefined => {
  const about = mcpStateLabel(server);
  switch (server.state) {
    case 'ready':
      return server.tool_count == null
        ? undefined
        : { label: `${server.tool_count} 个工具`, about };
    case 'disabled':
      return undefined;
    case 'not_trusted':
      return { label: '未信任', tone: 'warning', about };
    case 'config_changed':
      return { label: '有变化', tone: 'warning', about };
    case 'invalid':
      return { label: '不能用', tone: 'danger', about };
    case 'starting':
      return { label: '正在启动', about };
    case 'failed':
      return { label: '没启动', tone: 'danger', about };
    case 'sign_in_required':
      return { label: '需要登录', tone: 'warning', about };
  }
};

export const transportSummary = (config: McpServerConfig): string =>
  config.transport.type === 'stdio'
    ? [config.transport.command, ...(config.transport.arguments ?? [])].join(' ')
    : config.transport.url;

/** An untrusted or changed server is trusted first, never switched on as if it would run. */
export const mcpNeedsTrust = (server: McpServerView) =>
  server.state === 'not_trusted' || server.state === 'config_changed';

export const mcpSwitchable = (server: McpServerView) =>
  server.state === 'disabled' ||
  (server.config.enabled && !mcpNeedsTrust(server) && server.state !== 'invalid');

/** How a server signs in, as trust covers it: where a secret goes or the OAuth client and
 * scopes, or a program's secret variable names. Never a secret. */
export function authSummary(config: McpServerConfig): string | undefined {
  const transport = config.transport;
  if (transport.type === 'stdio') {
    const names = (transport.secret_environment ?? []).map((entry) => entry.name);
    return names.length ? `带密钥的环境变量：${names.join('、')}` : undefined;
  }
  const auth = transport.auth;
  if (!auth) return undefined;
  if (auth.type === 'secret')
    return `认证：密钥（${auth.header ? `请求头 ${auth.header}` : 'Authorization: Bearer'}），由 Aura 的网络网关附加`;
  const scopes = auth.scopes?.length ? auth.scopes.join(' ') : '按服务器的要求';
  return `认证：OAuth 登录（客户端 ID：${auth.client_id ?? '自动注册'}；权限：${scopes}）`;
}

/** What trusting a server covers: its program and arguments, or its address and headers;
 * and how it signs in. */
export const trustSummary = (config: McpServerConfig): string =>
  [
    ...(config.transport.type === 'stdio'
      ? [transportSummary(config)]
      : [
          config.transport.url,
          ...(config.transport.headers ?? []).map(({ name, value }) => `请求头 ${name}: ${value}`),
        ]),
    authSummary(config),
  ]
    .filter((line): line is string => line !== undefined)
    .join('\n');

/** `NAME=value` lines ↔ entries; blank lines are ignored. */
export const parsePairs = (text: string, separator: '=' | ':') =>
  text
    .split(/\r?\n/u)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const at = line.indexOf(separator);
      return at < 0
        ? { name: line, value: '' }
        : { name: line.slice(0, at).trim(), value: line.slice(at + 1).trim() };
    });

export const formatPairs = (
  entries: ReadonlyArray<{ name: string; value: string }> | undefined,
  separator: '=' | ':',
) =>
  (entries ?? [])
    .map(({ name, value }) => `${name}${separator}${separator === ':' ? ' ' : ''}${value}`)
    .join('\n');
