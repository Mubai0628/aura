import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  webOrigin,
  type CleanupPreview,
  type PrivacyCommand,
  type PrivacyPanel,
} from '../../../shared/browser-privacy';
import type { BrowserPageState } from '../../../shared/browser-api';
import { AppIcon } from '../app-icons';
import { browserApi } from './bridge';
import './site-privacy.css';

export function ClearScope({
  view,
  busy,
  cancel,
  confirm,
  hasOriginHeader = false,
}: {
  hasOriginHeader?: boolean;
  view: CleanupPreview;
  busy: boolean;
  cancel: () => void;
  confirm: () => void;
}) {
  const site = view.origin;
  return (
    <section className="browser-clear-scope">
      <strong>{site ? '清除本站数据？' : '清除全部浏览数据？'}</strong>
      {site ? (
        <>
          <p>{hasOriginHeader ? '本站' : site} 的本地存储和相关第三方分区将被清除。</p>
          <p>{view.domain} 及其子域的 Cookie 将被清除，其他会话也可能需要重新登录。</p>
          {view.affected
            .filter((item) => item !== site)
            .map((item) => (
              <div className="browser-site-label" key={item}>
                {item}
              </div>
            ))}
        </>
      ) : (
        <p>这会清除所有网站的本地登录状态、站点存储和缓存。</p>
      )}
      <p>将关闭 {view.tabs} 个相关标签页，未保存的表单会丢失。已保存的密码保留。</p>
      <div className="browser-privacy-actions">
        <button type="button" className="button is-small" disabled={busy} onClick={cancel}>
          取消
        </button>
        <button
          type="button"
          className="button is-small danger-action"
          disabled={busy}
          onClick={confirm}
        >
          清除
        </button>
      </div>
    </section>
  );
}

export function SitePrivacy({
  state,
  visible,
  children,
}: {
  state: BrowserPageState | undefined;
  visible: boolean;
  children: ReactNode;
}) {
  const origin = webOrigin(state?.url);
  const ready = visible && origin && !state?.closed && !state?.loading;
  return (
    <div className="browser-address-site" data-origin={origin ? true : undefined}>
      {children}
      {visible && state && origin && !state.closed ? (
        <SiteTools
          key={[state.sessionId, state.pageId, origin].join('/')}
          origin={origin}
          state={state}
          ready={!!ready}
        />
      ) : null}
    </div>
  );
}

function SiteTools({
  state,
  origin,
  ready,
}: {
  state: BrowserPageState;
  origin: string;
  ready: boolean;
}) {
  const { sessionId, pageId, loginRevision, url, userInControl, handedAs } = state;
  const [panel, setPanel] = useState<PrivacyPanel>();
  const [which, show] = useState<'site' | 'key'>();
  const [scope, setScope] = useState<CleanupPreview>();
  const [feedback, say] = useState('');
  const [busy, setBusy] = useState(false);
  const [saved, markSaved] = useState(false);
  const [attempt, refresh] = useState(0);
  const tools = useRef<HTMLDivElement>(null);
  const anchor = useRef<HTMLButtonElement | null>(null);
  const token = panel?.authorization;
  const key = panel?.suggestion || !!panel?.accounts.length;
  useEffect(() => {
    if (!ready || !origin.startsWith('https:')) return;
    let live = true;
    const api = browserApi();
    void api?.privacy?.({ kind: 'inspect', sessionId, pageId }).then((reply) => {
      if (!live) return;
      if (reply.ok && 'accounts' in reply) setPanel(reply);
      else if (!reply.ok) say(reply.message);
    });
    return () => {
      live = false;
    };
  }, [sessionId, pageId, ready, loginRevision, url, userInControl, handedAs, origin, attempt]);
  useEffect(() => {
    if (!which) return;
    const outside = (event: PointerEvent) => {
      if (!busy && !tools.current?.contains(event.target as Node)) show(undefined);
    };
    const escape = (event: KeyboardEvent) => {
      if (!busy && event.key === 'Escape') {
        event.preventDefault();
        show(undefined);
        anchor.current?.focus();
      }
    };
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('keydown', escape, true);
    return () => {
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', escape, true);
    };
  }, [which, busy]);
  useEffect(() => {
    if (!saved) return;
    const timer = setTimeout(() => markSaved(false), 1200);
    return () => clearTimeout(timer);
  }, [saved]);
  const act = async (command: PrivacyCommand) => {
    if (busy) return;
    setBusy(true);
    say('');
    try {
      const result = await browserApi()?.privacy(command);
      if (!result?.ok) {
        say(result?.message ?? '浏览器未响应。');
        refresh((v) => v + 1);
        return;
      }
      if ('preview' in result) {
        setScope(result.preview);
        return;
      }
      if (command.kind === 'save' || command.kind === 'fill') markSaved(true);
      setPanel(undefined);
      show(undefined);
      refresh((v) => v + 1);
    } finally {
      setBusy(false);
    }
  };
  const toggle = (kind: 'site' | 'key', button: HTMLButtonElement) => {
    anchor.current = button;
    setScope(undefined);
    say('');
    show(kind === which ? undefined : kind);
    if (kind === 'key') refresh((v) => v + 1);
  };
  const title = which === 'key' ? '账号和密码' : '站点信息';
  const choice = (kind: 'save' | 'never' | 'dismiss') => {
    if (token) void act({ kind, sessionId, pageId, authorization: token });
  };
  return (
    <div ref={tools} className="browser-site-tools">
      <button
        className="icon-button browser-identity"
        type="button"
        aria-label="站点信息"
        title="站点信息"
        aria-expanded={which === 'site'}
        onClick={(e) => toggle('site', e.currentTarget)}
      >
        <AppIcon name="shield" size={14} />
      </button>
      {(key || saved || which === 'key') && ready ? (
        <button
          className="icon-button browser-keys"
          data-offer={!!panel?.suggestion || undefined}
          type="button"
          aria-label="账号和密码"
          title={panel?.suggestion ? '可保存本次登录' : '账号和密码'}
          aria-expanded={which === 'key'}
          onClick={(e) => toggle('key', e.currentTarget)}
        >
          <AppIcon name={saved ? 'check' : 'key'} size={14} />
        </button>
      ) : null}
      {which ? (
        <div className="browser-site-popover" role="dialog" aria-label={title}>
          <header>
            <strong>{origin}</strong>
            <button
              className="icon-button"
              type="button"
              aria-label="关闭"
              disabled={busy}
              onClick={() => {
                show(undefined);
                anchor.current?.focus();
              }}
            >
              <AppIcon name="close" size={13} />
            </button>
          </header>
          {scope ? (
            <ClearScope
              hasOriginHeader
              view={scope}
              busy={busy}
              cancel={() => setScope(undefined)}
              confirm={() => void act({ kind: 'clear', id: scope.id })}
            />
          ) : which === 'site' ? (
            <>
              <p>{origin.startsWith('https:') ? 'HTTPS 连接' : 'HTTP 连接，请勿输入敏感信息。'}</p>
              {key ? (
                <button type="button" className="browser-site-row" onClick={() => show('key')}>
                  <AppIcon name="key" />
                  账号和密码
                </button>
              ) : null}
              <button
                type="button"
                className="browser-site-row"
                disabled={busy}
                onClick={() => void act({ kind: 'preview', origin })}
              >
                <AppIcon name="eraser" />
                清除本站数据
              </button>
            </>
          ) : (
            <>
              {panel?.suggestion ? (
                <>
                  <p>
                    {panel.suggestion.update ? '更新已保存的密码？' : '保存这次登录？'}{' '}
                    {panel.suggestion.label}
                  </p>
                  <div className="browser-privacy-actions">
                    <button
                      type="button"
                      className="text-button"
                      disabled={busy}
                      onClick={() => choice('never')}
                    >
                      本站不再询问
                    </button>
                    <button
                      type="button"
                      className="button is-small"
                      disabled={busy}
                      onClick={() => choice('dismiss')}
                    >
                      这次不保存
                    </button>
                    <button
                      type="button"
                      className="button is-small"
                      disabled={busy}
                      onClick={() => choice('save')}
                    >
                      {panel.suggestion.update ? '更新' : '保存'}
                    </button>
                  </div>
                </>
              ) : null}
              {panel?.accounts.map((account) => (
                <button
                  className="browser-site-row"
                  key={account.id}
                  type="button"
                  aria-label={'填充 ' + account.label}
                  disabled={busy || !token}
                  onClick={() => {
                    if (token)
                      void act({
                        kind: 'fill',
                        sessionId,
                        pageId,
                        id: account.id,
                        authorization: token,
                      });
                  }}
                >
                  <AppIcon name="key" />
                  {account.label}
                </button>
              ))}
              {!key ? <p>当前页面没有可填充的登录表单。</p> : null}
            </>
          )}
          {feedback ? <p role="alert">{feedback}</p> : null}
        </div>
      ) : null}
    </div>
  );
}
