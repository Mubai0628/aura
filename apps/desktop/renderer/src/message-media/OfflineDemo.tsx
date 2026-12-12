import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { CodeCopyButton } from '../markdown-copy';
import type { FileLinkScope } from '../files/file-links';
import { frameProximity, forgetFrame } from './corner-actions';
import { HtmlPreviewMode } from './html-context';
import { ExpansionButton } from './PreviewExpansion';
import { usePreviewExpansion } from './usePreviewExpansion';
import { useNearbyPage } from './useNearbyPage';
import './message-media.css';

type Page = { source: string } | { scope: FileLinkScope; path: string };
type Loaded = { html?: string; url?: string; error?: string };

export function OfflineDemo(props: Page) {
  const mode = useContext(HtmlPreviewMode);
  const streaming = mode === 'streaming';
  const ref = useRef<HTMLSpanElement>(null);
  const preview = usePreviewExpansion();
  const near = useNearbyPage(ref, mode === 'ready', preview.expanded);
  const [code, setCode] = useState(false);
  const [retry, setRetry] = useState(0);
  if (mode === 'off') return null;
  return (
    <span className="message-demo" ref={ref} data-streaming={streaming || undefined}>
      <span {...preview.surface}>
        {streaming ? (
          <span role="status">正在生成页面…</span>
        ) : near ? (
          <PageContent
            key={retry}
            preview={preview}
            page={props}
            code={code}
            toggle={() => setCode(!code)}
            retry={() => {
              setCode(false);
              setRetry((n) => n + 1);
            }}
          />
        ) : null}
      </span>
    </span>
  );
}

function PageContent({
  preview,
  page,
  code,
  toggle,
  retry,
}: {
  preview: ReturnType<typeof usePreviewExpansion>;
  page: Page;
  code: boolean;
  toggle: () => void;
  retry: () => void;
}) {
  const [loaded, setLoaded] = useState<Loaded>();
  const frame = useRef<HTMLIFrameElement>(null);
  usePageHints(frame, loaded?.url, preview.close);
  const source = 'source' in page ? page.source : undefined;
  const file = 'path' in page ? page.path : undefined;
  const session = 'scope' in page ? page.scope.session : undefined;
  const workspace = 'scope' in page ? page.scope.workspace : undefined;
  useEffect(() => {
    let stale = false;
    const load = async () => {
      let html = source;
      try {
        // Coalesce StrictMode remounts before issuing a single-use URL.
        await Promise.resolve();
        if (stale) return;
        if (html === undefined) {
          if (!file || !session || !workspace) throw new Error();
          const result = await window.aura.v1.readWorkspaceText({
            session_id: session,
            workspace_id: workspace,
            target: { path: file },
            range: { range_kind: 'full' },
            explicit_encoding: null,
          });
          if (stale) return;
          if (!result.ok) throw new Error();
          html = result.value.text;
        }
        const result = await window.aura.v1.offlinePreview(html);
        if (!stale)
          setLoaded(result.ok ? { html, url: result.url } : { html, error: result.message });
      } catch {
        if (!stale)
          setLoaded({
            ...(html === undefined ? {} : { html }),
            error:
              html === undefined
                ? '无法读取页面，请检查文件和读取权限。'
                : '页面预览不可用，可稍后重试。',
          });
      }
    };
    void load();
    return () => {
      stale = true;
    };
  }, [source, file, session, workspace]);
  if (!loaded) return <span role="status">正在载入页面…</span>;
  const { html, url, error } = loaded;
  const showCode = code || !url;
  const label = error ? '重新预览' : code ? '返回 HTML 预览' : '查看 HTML 源码';
  return (
    <>
      <span className="message-demo-actions">
        {url ? <ExpansionButton preview={preview} /> : null}
        {showCode && html !== undefined ? <CodeCopyButton source={() => html} /> : null}
        <button
          type="button"
          className="icon-button"
          aria-label={label}
          title={label}
          onClick={error ? retry : toggle}
        >
          <AppIcon key={label} name={error ? 'refresh' : code ? 'eye' : 'code'} />
        </button>
      </span>
      {error ? <span role="alert">{error}</span> : null}
      {url ? (
        <iframe
          ref={frame}
          hidden={showCode}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          title="HTML 离线预览"
          src={url}
        />
      ) : null}
      {showCode && html !== undefined ? (
        <code className="message-demo-source" tabIndex={0}>
          {html}
        </code>
      ) : null}
    </>
  );
}

// The page has an opaque origin. Its only effects are on its own presentation.
// A script cannot drive a resize loop, choose a screen position or reach another frame.
function usePageHints(
  frame: React.RefObject<HTMLIFrameElement | null>,
  url: string | undefined,
  close: () => void,
) {
  useLayoutEffect(() => {
    const element = frame.current;
    const host = element?.parentElement;
    const slot = host?.parentElement;
    if (!element || !host || !slot || !url) return;
    let measuredWidth: number | undefined;
    const receive = (event: MessageEvent<unknown>) => {
      if (event.source !== element.contentWindow || event.origin !== 'null') return;
      const hint = event.data;
      if (!hint || typeof hint !== 'object' || !('kind' in hint)) return;
      if (hint.kind === 'aura.preview.near') {
        if (!element.hidden && 'near' in hint && typeof hint.near === 'boolean')
          frameProximity(host, hint.near);
        return;
      }
      if (hint.kind === 'aura.preview.escape') {
        if (document.activeElement === element) close();
        return;
      }
      if (
        hint.kind !== 'aura.preview.height' ||
        host.hasAttribute('popover') ||
        !('height' in hint) ||
        typeof hint.height !== 'number' ||
        !Number.isFinite(hint.height) ||
        hint.height <= 0
      )
        return;
      const width = element.clientWidth;
      if (
        width === measuredWidth ||
        ('width' in hint &&
          (typeof hint.width !== 'number' ||
            !Number.isFinite(hint.width) ||
            Math.abs(hint.width - width) > 1))
      )
        return;
      measuredWidth = width;
      slot.style.setProperty('--page-height', Math.min(640, Math.ceil(hint.height)) + 'px');
    };
    window.addEventListener('message', receive);
    return () => {
      window.removeEventListener('message', receive);
      forgetFrame(host);
    };
  }, [frame, url, close]);
}
