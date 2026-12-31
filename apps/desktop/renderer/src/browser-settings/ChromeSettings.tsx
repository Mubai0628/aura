import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  ChromeConnectionState,
  ChromeControlStatus,
  ChromeExtensionFolder,
  ChromePairingCode,
} from '@aura/contracts/generated';

import type { ResultEnvelope } from '../../../shared/aura-api';
import { AppIcon } from '../app-icons';
import { userMessage } from '../agent-session/user-message';
import { remainingText } from '../browser/assist-time';
import { chromeControl } from '../chrome/bridge';
import { ToolIcon } from '../tool-icon';
import { StateRow, SwitchRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { usePolling } from '../ui/usePolling';
import { useReadOrder } from '../ui/useReadOrder';
import { Ask, Wipe } from '../ui/Wipe';
import './browser-settings.css';

/** How often the page reads Chrome control's state while it is open. */
export const STATUS_POLL_MS = 2_000;

/** Shown when the state cannot be read; the switch waits for it. */
const UNREADABLE = '读不到 Chrome 控制的状态，开关暂不可用。';

type Pending = 'enable' | 'pair' | 'forget' | 'folder';

const CONNECTION: Record<ChromeConnectionState, string> = {
  off: '已关闭',
  waiting: '等待扩展连接',
  pairing: '扩展正在配对',
  connected: '已连接',
};

/**
 * 设置 → 高级功能 → Chrome: the switch, the connection, pairing with Aura's extension and
 * forgetting it, and the folder the extension is loaded from.
 */
export function ChromeSettings({ coreReady }: { coreReady: boolean }) {
  const [status, setStatus] = useState<ChromeControlStatus>();
  const [code, setCode] = useState<ChromePairingCode>();
  const [folder, setFolder] = useState<ChromeExtensionFolder>();
  const [error, setError] = useState<string>();
  const [readFailure, setReadFailure] = useState<string>();
  const [pending, setPending] = useState<Pending>();
  const busyRef = useRef(false);
  const busy = pending !== undefined;
  const [confirming, setConfirming] = useState<'off' | 'forget'>();
  const [now, setNow] = useState(Date.now);

  const reads = useReadOrder();
  const read = useCallback(
    async (live: () => boolean = () => true) => {
      const asked = reads.begin();
      try {
        const result = await chromeControl()?.status();
        if (!live() || result === undefined || !reads.accept(asked)) return;
        if (result.ok) {
          setStatus(result.value);
          setReadFailure(undefined);
        } else {
          setReadFailure(userMessage(result.error, UNREADABLE));
        }
      } catch {
        if (live() && reads.accept(asked)) setReadFailure(UNREADABLE);
      }
    },
    [reads],
  );
  usePolling(coreReady && chromeControl() !== undefined ? read : undefined, STATUS_POLL_MS);
  useEffect(() => {
    if (code === undefined) return;
    const timer = setInterval(() => setNow(Date.now()), 1_000);
    return () => clearInterval(timer);
  }, [code]);
  // A code is shown until it pairs or runs out.
  const expired = code !== undefined && Date.parse(code.expires_at) <= now;
  const shownCode = expired || status?.paired ? undefined : code;

  const act = async <T,>(
    kind: Pending,
    work: () => Promise<ResultEnvelope<T>> | undefined,
    fallback: string,
  ): Promise<T | undefined> => {
    if (busyRef.current) return undefined;
    busyRef.current = true;
    setPending(kind);
    try {
      const result = await work();
      if (result === undefined) return undefined;
      if (!result.ok) {
        setError(userMessage(result.error, fallback));
        return undefined;
      }
      setError(undefined);
      // What the action returned is newer than any read still out.
      reads.settle();
      return result.value;
    } catch {
      setError(fallback);
      return undefined;
    } finally {
      busyRef.current = false;
      setPending(undefined);
    }
  };
  const setEnabled = async (enabled: boolean) => {
    if (status?.revision == null) return;
    const revision = status.revision;
    const next = await act(
      'enable',
      () => chromeControl()?.setEnabled({ expected_revision: revision, enabled }),
      'Chrome 设置没有保存，请重试。',
    );
    if (next !== undefined) setStatus(next);
    if (!enabled) setCode(undefined);
  };
  const pair = async () => {
    const next = await act(
      'pair',
      () => chromeControl()?.beginPairing(),
      '没有拿到配对码，请重试。',
    );
    if (next !== undefined) {
      setNow(Date.now());
      setCode(next);
    }
  };
  const forget = async () => {
    const next = await act('forget', () => chromeControl()?.revoke(), '没有断开扩展，请重试。');
    if (next !== undefined) setStatus(next);
  };
  const openFolder = async () => {
    const next = await act(
      'folder',
      () => chromeControl()?.openExtensionFolder(),
      '扩展文件夹没有打开，请再点一次。',
    );
    setFolder(next);
  };

  const ready = status?.revision != null && !busy;
  const enabled = status?.enabled;
  return (
    <Tile
      actions={
        <Stone
          busy={pending === 'folder'}
          disabled={busy}
          label="打开扩展文件夹"
          onClick={() => void openFolder()}
        >
          <ToolIcon name="folder-open" size={16} />
        </Stone>
      }
      name="Chrome"
    >
      <Wipe
        over={confirming === 'off'}
        other={
          <Ask
            busy={busy}
            question="忘记扩展并停止共享的标签页？"
            yes="关闭"
            onNo={() => setConfirming(undefined)}
            onYes={() => {
              setConfirming(undefined);
              void setEnabled(false);
            }}
          />
        }
      >
        <SwitchRow
          checked={enabled}
          disabled={!ready}
          hint="经扩展配对后操作你的标签页"
          name="允许控制 Chrome"
          onChange={(checked) => (checked ? void setEnabled(true) : setConfirming('off'))}
        >
          {status || (coreReady && readFailure === undefined) ? (
            <span className="setting-value" role="status">
              {status ? CONNECTION[status.connection] : '读取中…'}
            </span>
          ) : null}
        </SwitchRow>
      </Wipe>
      {enabled && status?.paired ? (
        <Wipe
          over={confirming === 'forget'}
          other={
            <Ask
              busy={busy}
              question="之后要重新输入配对码，断开？"
              yes="断开"
              onNo={() => setConfirming(undefined)}
              onYes={() => {
                setConfirming(undefined);
                void forget();
              }}
            />
          }
        >
          <StateRow name="已配对的扩展">
            <span className="setting-value is-code">{status.paired.extension_id.slice(0, 8)}…</span>
            <Stone
              busy={pending === 'forget'}
              disabled={!ready}
              label="断开并忘记"
              tone="danger"
              onClick={() => setConfirming('forget')}
            >
              <AppIcon name="close" />
            </Stone>
          </StateRow>
        </Wipe>
      ) : null}
      {enabled && !status?.paired ? (
        <StateRow name={shownCode ? '配对码' : '尚未配对'} tone={shownCode ? 'ready' : 'idle'}>
          {shownCode ? (
            <>
              <span aria-label="配对码" className="chrome-pairing-code">
                {shownCode.code.slice(0, 4)} {shownCode.code.slice(4)}
              </span>
              <span className="setting-value" role="timer">
                剩余 {remainingText(Date.parse(shownCode.expires_at) - now)}
              </span>
            </>
          ) : (
            <Stone
              busy={pending === 'pair'}
              disabled={!ready}
              label="配对"
              onClick={() => void pair()}
            >
              <AppIcon name="plug" />
            </Stone>
          )}
        </StateRow>
      ) : null}
      {folder ? (
        <p>
          {folder.opened ? null : '扩展文件夹没有打开，可以在文件资源管理器里手动打开：'}
          <code>{folder.path}</code>
        </p>
      ) : null}
      {enabled && status && !status.registered ? (
        <p role="alert">Chrome 还找不到 Aura：请关掉“允许控制 Chrome”再打开。</p>
      ) : null}
      {readFailure === undefined ? null : (
        <p role="alert">
          {readFailure}
          <button className="button is-small" onClick={() => void read()} type="button">
            重试
          </button>
        </p>
      )}
      {error !== undefined || status?.issue ? <p role="alert">{error ?? status?.issue}</p> : null}
    </Tile>
  );
}
