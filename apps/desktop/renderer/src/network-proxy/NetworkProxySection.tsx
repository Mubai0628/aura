import { usePendingSetting } from '../ui/setting-drafts';
import { useState } from 'react';
import { AppIcon } from '../app-icons';
import {
  PROBE_NOT_SENT,
  probeFailure,
  settingsNotRead,
  settingsNotSaved,
} from '../tool-settings/failure-words';
import { useAgentConfiguration } from '../tool-settings/useAgentConfiguration';
import { ToolIcon } from '../tool-icon';
import { HintName } from '../ui/HintName';
import { StateRow } from '../ui/SettingRow';
import { GroupName, Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { Ask, Wipe } from '../ui/Wipe';
import {
  fromView,
  loopbackHost,
  portNumber,
  proxyText,
  recoveryQuestion,
  wireHost,
  type Protocol,
  type ProxyDraft,
} from './proxy-draft';

/**
 * Aura's own proxy on one line. Model requests and tools take it while it is switched on;
 * otherwise they follow the system, whose proxy is shown under it.
 */
export function NetworkProxySection() {
  const { view, loadError, busy, reload, commit } = useAgentConfiguration();
  const [draft, setDraft] = useState<ProxyDraft>();
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState<{ words: string; from: 'save' | 'restore' }>();
  const [said, setSaid] = useState<string>();
  const value = draft ?? (view === undefined ? undefined : fromView(view));
  const system = view?.system_network_proxy;
  // Followed only while Aura's own proxy is switched off.
  const followed = value?.enabled === true ? undefined : (system?.proxy ?? undefined);
  const port = value === undefined ? undefined : portNumber(value.port);
  const hostError =
    value !== undefined && value.host !== '' && !loopbackHost(value.host)
      ? '只允许本机回环地址（127.0.0.0/8、::1 或 localhost）'
      : undefined;
  const addressReady = value !== undefined && loopbackHost(value.host) && port !== undefined;
  const canSave =
    value !== undefined &&
    (addressReady || (!value.enabled && value.host === '' && value.port === ''));
  const probeTarget =
    addressReady && port !== undefined
      ? { protocol: value.protocol, host: wireHost(value.host), port }
      : followed;
  const recovery = view?.network_proxy_recovery ?? undefined;
  const locked = busy || value === undefined;

  const quiet = () => {
    setError(undefined);
    setSaid(undefined);
  };
  const edit = (next: Partial<ProxyDraft>) => {
    if (value === undefined) return;
    setDraft({ ...value, ...next });
    quiet();
  };
  const save = async () => {
    if (value === undefined || !canSave || busy) return;
    quiet();
    const outcome = await commit({
      network_proxy:
        value.host === '' && !value.enabled
          ? null
          : {
              enabled: value.enabled,
              protocol: value.protocol,
              host: wireHost(value.host),
              port: port ?? 0,
            },
    });
    if (outcome.error !== undefined) return setError({ words: outcome.error, from: 'save' });
    setDraft(undefined);
    setSaid('网络代理已保存。');
    return true;
  };
  usePendingSetting({
    name: '网络代理',
    dirty: !!draft && !!view && JSON.stringify(draft) !== JSON.stringify(fromView(view)),
    busy: locked,
    blocked: !canSave ? '请先填写有效的代理地址和端口。' : undefined,
    save: async () => (await save()) === true,
  });
  const restore = async () => {
    if (recovery === undefined) return;
    quiet();
    const outcome = await commit(
      { network_proxy: recovery.proxy ?? null },
      recovery.expected_revision,
    );
    setAsking(false);
    if (outcome.error !== undefined) return setError({ words: outcome.error, from: 'restore' });
    setDraft(undefined);
    setSaid('网络代理已恢复。');
  };
  const test = async () => {
    if (probeTarget === undefined) return;
    quiet();
    try {
      const { protocol, host, port: at } = probeTarget;
      const result = await window.aura.v1.testAgentNetworkProxy({ protocol, host, port: at });
      setSaid(result.ok ? result.value.message : probeFailure(result.error));
    } catch {
      setSaid(PROBE_NOT_SENT);
    }
  };

  return (
    <>
      <GroupName name="网络" />
      <Tile label="网络代理">
        <Wipe
          other={
            <Ask
              about="只恢复网络代理，其他设置保持当前值。"
              busy={busy}
              question={recoveryQuestion(recovery)}
              tone="ink"
              yes="恢复"
              onNo={() => setAsking(false)}
              onYes={() => void restore()}
            />
          }
          over={asking}
        >
          <form
            className="setting-row proxy-line"
            onSubmit={(event) => {
              event.preventDefault();
              void save();
            }}
          >
            <ToggleSwitch
              checked={value?.enabled}
              disabled={locked}
              label="启用网络代理"
              onCheckedChange={(enabled) => edit({ enabled })}
            />
            <HintName name="网络代理" />
            <select
              aria-label="代理协议"
              className="small-field"
              disabled={locked}
              value={value?.protocol ?? 'http'}
              onChange={(event) => edit({ protocol: event.target.value as Protocol })}
            >
              <option value="http">HTTP</option>
              <option value="socks5">SOCKS5</option>
            </select>
            <input
              aria-invalid={hostError ? true : undefined}
              aria-label="代理地址"
              className="line-field"
              disabled={locked}
              placeholder="127.0.0.1"
              value={value?.host ?? ''}
              onChange={(event) => edit({ host: event.target.value.trim() })}
            />
            <input
              aria-label="代理端口"
              className="small-field is-number"
              disabled={locked}
              inputMode="numeric"
              placeholder="10809"
              value={value?.port ?? ''}
              onChange={(event) => edit({ port: event.target.value.trim() })}
            />
            <Stone
              disabled={probeTarget === undefined || locked}
              label="测试连接"
              onClick={() => void test()}
            >
              <AppIcon name="bolt" />
            </Stone>
            <Stone
              disabled={locked || recovery === undefined}
              label="恢复上一版有效代理"
              tip={recovery === undefined ? '没有上一版可恢复' : '恢复上一版'}
              onClick={() => setAsking(true)}
            >
              <ToolIcon name="undo-2" />
            </Stone>
            <Stone
              busy={busy}
              disabled={!canSave || busy}
              label="保存网络代理"
              submit
              tip="保存"
              tone="ink"
            >
              <AppIcon name="check" />
            </Stone>
          </form>
        </Wipe>
        {value?.enabled === false && followed !== undefined ? (
          <StateRow name="系统代理">
            <output className="setting-value is-code">{proxyText(followed)}</output>
          </StateRow>
        ) : null}
        {value?.enabled === false && followed === undefined && system?.issue ? (
          <p role="status">{system.issue}</p>
        ) : null}
        {view === undefined && loadError !== undefined ? (
          <p role="alert">
            {settingsNotRead(loadError, '代理设置', '现在不能修改代理。')}
            <button className="button" type="button" onClick={() => void reload()}>
              重新读取
            </button>
          </p>
        ) : null}
        {view?.network_proxy_diagnostic && draft === undefined ? (
          <p role="alert">{view.network_proxy_diagnostic}</p>
        ) : null}
        {hostError ? <p role="alert">{hostError}</p> : null}
        {error ? (
          <p role="alert">
            {error.from === 'save'
              ? settingsNotSaved(
                  error.words,
                  '代理设置没有保存',
                  '仍按原来的设置联网',
                  '请检查后再保存',
                )
              : settingsNotSaved(error.words, '代理设置没有恢复', '当前设置不变', '请核对后再恢复')}
          </p>
        ) : null}
        {said ? <p role="status">{said}</p> : null}
      </Tile>
    </>
  );
}
