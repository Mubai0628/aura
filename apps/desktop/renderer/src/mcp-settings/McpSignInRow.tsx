import type { McpServerView } from '@aura/contracts/generated';
import { useState } from 'react';
import { copyText } from '../clipboard';

/**
 * A server's OAuth sign-in: the state and signing in or out on one line, the last problem, and
 * the link to copy when no browser opened. Tokens never reach this page. The link is a long
 * unbroken address, so it gets its own block that may break anywhere instead of widening the page.
 */
export function McpSignInRow({
  server,
  link,
  locked,
  onSignIn,
  onSignOut,
}: {
  server: McpServerView;
  link: string | undefined;
  locked: boolean;
  onSignIn: () => void;
  onSignOut: () => void;
}) {
  const [copied, setCopied] = useState<{ error: string | undefined }>();
  const sign = server.sign_in;
  if (!sign) return null;
  const copy = async (address: string) =>
    setCopied({ error: await copyText(address, '链接没有复制成功，请选中地址后手动复制。') });
  const status = sign.signed_in
    ? '已登录'
    : sign.pending
      ? `正在等待浏览器里的登录${sign.authorization_server ? `（${sign.authorization_server}）` : ''}…`
      : server.state === 'sign_in_required'
        ? '需要登录'
        : undefined;
  const needed = server.state === 'sign_in_required';
  return (
    <div className="mcp-sign-in" role="group" aria-label={`${server.config.display_name} 的登录`}>
      {status || needed ? (
        <div className="setting-row">
          <span className="setting-row-name">{status}</span>
          {needed ? (
            <button
              type="button"
              className="button is-primary is-small"
              disabled={locked}
              onClick={onSignIn}
            >
              在浏览器中登录
            </button>
          ) : null}
          {sign.signed_in ? (
            <button type="button" className="button is-small" disabled={locked} onClick={onSignOut}>
              退出登录
            </button>
          ) : null}
        </div>
      ) : null}
      {sign.last_error && !sign.signed_in ? (
        <p role="alert">上次登录没有完成：{sign.last_error}</p>
      ) : null}
      {link && !sign.signed_in ? (
        <>
          <div className="setting-row">
            <span className="setting-row-name">浏览器没有打开时，用这个地址</span>
            {copied === undefined ? null : copied.error === undefined ? (
              <span className="setting-value" role="status">
                已复制
              </span>
            ) : null}
            <button type="button" className="button is-small" onClick={() => void copy(link)}>
              复制链接
            </button>
          </div>
          {copied?.error ? <p role="alert">{copied.error}</p> : null}
          <code className="mcp-sign-in-link code-block">{link}</code>
        </>
      ) : null}
    </div>
  );
}
