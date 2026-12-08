import { useState } from 'react';
import type { WebServiceSettingV1 } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { HttpCredentials } from '../tool-credentials/HttpCredentials';
import { ValueRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { settingsNotSaved } from './failure-words';
import type { ConfigurationOwner } from './useAgentConfiguration';

/**
 * Which service web.search and web.fetch use (DeepSeek's, through a DeepSeek connection's own
 * key, or this computer's own) and the credentials http.request may send.
 */
export function WebTile({ configuration }: { configuration: ConfigurationOwner }) {
  const { view, busy, commit } = configuration;
  const [error, setError] = useState<string>();
  const [open, setOpen] = useState(false);
  const connections = view?.web_service_connections ?? [];
  const current = view?.web_service ?? { kind: 'automatic' };
  const value = current.kind === 'deepseek' ? `deepseek:${current.endpoint_id}` : current.kind;
  const http = view?.tools?.find((tool) => tool.name === 'http.request');
  const choose = async (next: string) => {
    const web_service: WebServiceSettingV1 = next.startsWith('deepseek:')
      ? { kind: 'deepseek', endpoint_id: next.slice('deepseek:'.length) }
      : next === 'local'
        ? { kind: 'local' }
        : { kind: 'automatic' };
    setError((await commit({ web_service })).error);
  };
  return (
    <Tile name="网页">
      <ValueRow name="搜索与抓取" hint="web.search 和 web.fetch 使用的服务">
        <select
          aria-label="网页搜索与抓取服务"
          className="small-field"
          disabled={busy || view === undefined}
          value={value}
          onChange={(event) => void choose(event.target.value)}
        >
          <option value="automatic">自动</option>
          {connections.map((connection) => (
            <option key={connection.endpoint_id} value={`deepseek:${connection.endpoint_id}`}>
              DeepSeek · {connection.display_name}
            </option>
          ))}
          {current.kind === 'deepseek' &&
          !connections.some((connection) => connection.endpoint_id === current.endpoint_id) ? (
            <option value={value}>DeepSeek · 已不可用的连接</option>
          ) : null}
          <option value="local">本机</option>
        </select>
      </ValueRow>
      {error === undefined ? null : (
        <p role="alert">
          {settingsNotSaved(error, '网页服务没有切换', '仍在使用原来的服务', '请稍后再试')}
        </p>
      )}
      {http ? (
        <ValueRow name="HTTP 凭据" hint="http.request 带上的密钥与允许的网站">
          <Stone label="管理 HTTP 凭据" tip="管理" onClick={() => setOpen(true)}>
            <AppIcon name="settings" />
          </Stone>
        </ValueRow>
      ) : null}
      {http && open ? (
        <HttpCredentials toolId={http.tool_id} onClose={() => setOpen(false)} />
      ) : null}
    </Tile>
  );
}
