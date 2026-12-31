import { useEffect, useState } from 'react';
import type {
  CleanupPreview,
  PrivacyPanel,
  SiteAccount,
  PrivacyCommand,
} from '../../../shared/browser-privacy';
import { AppIcon } from '../app-icons';
import { browserApi } from '../browser/bridge';
import { ClearScope } from '../browser/SitePrivacy';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';

type View = 'manage' | 'all';
export function BrowserAccounts({ ready }: { ready: boolean }) {
  const [view, setView] = useState<View>();
  const [cleared, setCleared] = useState(false);
  useEffect(() => {
    if (!cleared) return;
    const timer = setTimeout(() => setCleared(false), 1800);
    return () => clearTimeout(timer);
  }, [cleared]);
  return (
    <>
      {cleared ? (
        <span className="setting-value" role="status">
          已清除
        </span>
      ) : null}
      <Stone label="管理保存的账号" disabled={!ready} onClick={() => setView('manage')}>
        <AppIcon name="key" />
      </Stone>
      <Stone label="清除浏览数据" disabled={!ready} tone="danger" onClick={() => setView('all')}>
        <AppIcon name="eraser" />
      </Stone>
      {view ? (
        <AccountDialog
          view={view}
          close={() => setView(undefined)}
          cleared={() => setCleared(true)}
        />
      ) : null}
    </>
  );
}

function AccountDialog({
  view,
  close,
  cleared,
}: {
  view: View;
  close: () => void;
  cleared: () => void;
}) {
  const [query, filter] = useState('');
  const [scope, preview] = useState<CleanupPreview>();
  const [remove, ask] = useState<SiteAccount>();
  const [store, show] = useState<PrivacyPanel>();
  const [error, notice] = useState('');
  const [version, reload] = useState(0);
  const [busy, lock] = useState(false);
  useEffect(() => {
    let active = true;
    void browserApi()
      ?.privacy(view === 'all' ? { kind: 'preview', origin: null } : { kind: 'list' })
      .then((reply) => {
        if (!active) return;
        if (!reply.ok) notice(reply.message);
        else if ('preview' in reply) preview(reply.preview);
        else if ('accounts' in reply) show(reply);
      });
    return () => {
      active = false;
    };
  }, [view, version]);
  const act = async (command: PrivacyCommand) => {
    if (busy) return;
    lock(true);
    notice('');
    try {
      const reply = await browserApi()?.privacy(command);
      if (!reply?.ok) {
        notice(reply?.message ?? '操作没有完成，请重新核对。');
        preview(undefined);
        ask(undefined);
        return;
      }
      if ('preview' in reply) {
        preview(reply.preview);
        return;
      }
      if (command.kind === 'clear') {
        cleared();
        if (view === 'all') {
          close();
          return;
        }
      }
      ask(undefined);
      preview(undefined);
      reload((v) => v + 1);
    } finally {
      lock(false);
    }
  };
  const contains = (text: string) => text.toLowerCase().includes(query.toLowerCase().trim());
  const choices = store?.accounts.filter((a) => contains(a.origin + ' ' + a.label)) ?? [];
  const sites = store?.origins.filter(contains) ?? [];
  const blocked = store?.blocked.filter(contains) ?? [];
  return (
    <SmallDialog
      title={view === 'all' ? '清除浏览数据' : '账号与站点数据'}
      onClose={close}
      locked={busy}
    >
      <div className="browser-account-list">
        {error ? (
          <div role="alert">
            {error}{' '}
            <button
              type="button"
              className="button is-small"
              onClick={() => {
                notice('');
                reload((v) => v + 1);
              }}
            >
              重新核对
            </button>
          </div>
        ) : null}
        {scope ? (
          <ClearScope
            view={scope}
            busy={busy}
            cancel={() => (view === 'all' ? close() : preview(undefined))}
            confirm={() => void act({ kind: 'clear', id: scope.id })}
          />
        ) : remove ? (
          <section className="browser-clear-scope">
            <strong>{remove.origin}</strong>
            <p>删除 {remove.label} 的密码？网站登录状态可能仍然有效。</p>
            <div className="browser-privacy-actions">
              <button
                className="button is-small"
                type="button"
                disabled={busy}
                onClick={() => ask(undefined)}
              >
                取消
              </button>
              <button
                className="button is-small"
                type="button"
                disabled={busy}
                onClick={() => void act({ kind: 'delete', id: remove.id })}
              >
                删除
              </button>
            </div>
          </section>
        ) : view === 'manage' ? (
          <>
            <input
              type="search"
              aria-label="搜索账号或站点"
              placeholder="搜索账号或站点"
              value={query}
              onChange={(e) => filter(e.target.value)}
            />
            {store?.unavailable ? (
              <p role="alert">账号库暂时不可用，仍可在网页中手动登录。</p>
            ) : null}
            {choices.length ? <h3>已保存的账号</h3> : null}
            {choices.map((a) => (
              <div className="browser-account-row" key={a.id}>
                <div>
                  <div className="browser-site-label">{a.origin}</div>
                  <span>{a.label}</span>
                </div>
                <button
                  type="button"
                  className="icon-button"
                  disabled={busy}
                  title="删除密码"
                  aria-label={'删除 ' + a.label}
                  onClick={() => ask(a)}
                >
                  <AppIcon name="close" />
                </button>
              </div>
            ))}
            {blocked.length ? <h3>不再询问保存</h3> : null}
            {blocked.map((origin) => (
              <div className="browser-account-row" key={origin}>
                <div className="browser-site-label">{origin}</div>
                <button
                  className="button is-small"
                  type="button"
                  disabled={busy}
                  onClick={() => void act({ kind: 'unblock', origin })}
                >
                  允许询问
                </button>
              </div>
            ))}
            {sites.length ? <h3>站点数据</h3> : null}
            {sites.map((origin) => (
              <div className="browser-account-row" key={origin}>
                <div className="browser-site-label">{origin}</div>
                <button
                  className="icon-button"
                  type="button"
                  aria-label={'清除 ' + origin}
                  disabled={busy}
                  title="清除本站数据"
                  onClick={() => void act({ kind: 'preview', origin })}
                >
                  <AppIcon name="eraser" />
                </button>
              </div>
            ))}
            {store && !sites.length && !choices.length && !blocked.length ? (
              <p>{query ? '没有匹配的账号或网站。' : '暂无保存的账号或网站。'}</p>
            ) : null}
          </>
        ) : null}
      </div>
    </SmallDialog>
  );
}
