import type {
  AgentNetworkProxyRecoveryPreviewV1,
  AgentToolSettingsView,
  ToolNetworkProxyV1,
} from '@aura/contracts/generated';

export type Protocol = 'http' | 'socks5';
export interface ProxyDraft {
  enabled: boolean;
  protocol: Protocol;
  host: string;
  port: string;
}

const EMPTY: ProxyDraft = { enabled: false, protocol: 'http', host: '', port: '' };

export function fromView(view: AgentToolSettingsView): ProxyDraft {
  const source = view.network_proxy_draft ?? view.network_proxy;
  if (source === undefined || source === null) return EMPTY;
  return {
    enabled: source.enabled,
    protocol: source.protocol === 'socks5' ? 'socks5' : 'http',
    host: source.host,
    port: source.port === 0 ? '' : String(source.port),
  };
}

export function loopbackHost(host: string): boolean {
  if (host.toLowerCase() === 'localhost' || host === '::1') return true;
  const match = /^127\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
  return match !== null && match.slice(1).every((part) => Number(part) <= 255);
}

/** The contract spells the alias in lower case; the form accepts any case. */
export function wireHost(host: string): string {
  return host.toLowerCase() === 'localhost' ? 'localhost' : host;
}

/** A proxy as protocol and address. */
export function proxyText(proxy: ToolNetworkProxyV1): string {
  const host = proxy.host.includes(':') ? `[${proxy.host}]` : proxy.host;
  return `${proxy.protocol === 'socks5' ? 'SOCKS5' : 'HTTP'} ${host}:${proxy.port}`;
}

export function portNumber(port: string): number | undefined {
  if (!/^\d+$/.test(port)) return undefined;
  const value = Number(port);
  return value >= 1 && value <= 65535 ? value : undefined;
}

/** What restoring the last working proxy would do. */
export function recoveryQuestion(recovery: AgentNetworkProxyRecoveryPreviewV1 | undefined): string {
  const proxy = recovery?.proxy;
  if (proxy == null) return '关闭网络代理，改为跟随系统？';
  return `恢复为${proxy.enabled ? '启用' : '停用'} ${proxyText(proxy)}？`;
}
