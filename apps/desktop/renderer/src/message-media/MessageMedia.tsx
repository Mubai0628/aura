import { useCallback, useEffect, useRef, useState } from 'react';
import type { FileLinkScope } from '../files/file-links';
import { mediaKind } from '../files/file-paths';
import { readFile } from '../files/file-reads';
import { OfflineDemo } from './OfflineDemo';
import { PicturePreview } from '../composer-attachments/PicturePreview';
import { useContextMenu } from '../ui/useContextMenu';
import { ExpansionButton } from './PreviewExpansion';
import { usePreviewExpansion } from './usePreviewExpansion';
import { mediaMenu } from './media-menu';
import './message-media.css';

// Fetch a scoped stream only as its paragraph approaches the viewport.
// Inline mentions, outside paths and remote links remain ordinary text or links.
export function MessageMedia({
  scope,
  path,
  label,
}: {
  scope: FileLinkScope;
  path: string;
  label: string;
}) {
  const ref = useRef<HTMLSpanElement>(null);
  const [src, setSrc] = useState<string>();
  const [error, setError] = useState<string>();
  const kind = mediaKind(path);
  const videoPreview = usePreviewExpansion();
  const [viewing, setViewing] = useState(false);
  const closePicture = useCallback(() => setViewing(false), []);
  const openPicture = () => setViewing(true);
  const menu = useContextMenu();
  const { session, workspace } = scope;
  useEffect(() => {
    const host = ref.current;
    if (!host || !kind) return;
    let stale = false;
    const load = async () => {
      const content = await readFile({ session, workspace }, path);
      if (stale) return;
      if (content.kind === 'media') setSrc(content.src);
      else setError(content.kind === 'error' ? content.message : '暂时无法预览这个文件。');
    };
    if (typeof IntersectionObserver === 'undefined') {
      void load();
      return () => {
        stale = true;
      };
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          observer.disconnect();
          void load();
        }
      },
      { root: host.closest('.conversation-scroll'), rootMargin: '480px 0px' },
    );
    observer.observe(host);
    return () => {
      stale = true;
      observer.disconnect();
    };
  }, [kind, path, session, workspace]);
  if (!kind) return /\.html?$/iu.test(path) ? <OfflineDemo scope={scope} path={path} /> : null;
  const failed = () => {
    videoPreview.close();
    closePicture();
    setError('无法显示这个媒体文件，可点击文件名查看。');
  };
  const dimensions = (width: number, height: number) => {
    const node = ref.current;
    if (!node || width <= 0 || height <= 0) return;
    node.style.setProperty('--media-width', width + 'px');
    node.style.setProperty('--media-ratio', String(width / height));
  };
  return (
    <>
      <span
        className="message-media"
        ref={ref}
        data-kind={kind}
        data-failed={error ? '' : undefined}
        onContextMenu={(event) =>
          menu.open(
            event,
            label + ' 的操作',
            mediaMenu(
              scope,
              path,
              event.currentTarget,
              kind === 'image'
                ? { label: '全屏预览', expanded: false, toggle: openPicture }
                : videoPreview,
            ),
          )
        }
      >
        {error ? (
          <span role="status">{error}</span>
        ) : !src ? null : kind === 'image' ? (
          <button
            type="button"
            className="message-image-open"
            aria-label={`预览 ${label}`}
            aria-haspopup="dialog"
            title="全屏预览"
            onClick={openPicture}
          >
            <img
              src={src}
              alt={label}
              decoding="async"
              onError={failed}
              onLoad={({ currentTarget: img }) => dimensions(img.naturalWidth, img.naturalHeight)}
            />
          </button>
        ) : (
          <span {...videoPreview.surface}>
            {kind === 'video' ? (
              <>
                <video
                  controls
                  controlsList="nofullscreen"
                  playsInline
                  preload="metadata"
                  src={src}
                  aria-label={label}
                  onError={failed}
                  onLoadedMetadata={({ currentTarget: video }) =>
                    dimensions(video.videoWidth, video.videoHeight)
                  }
                />
                <span className="message-demo-actions">
                  <ExpansionButton preview={videoPreview} />
                </span>
              </>
            ) : (
              <audio controls preload="metadata" src={src} aria-label={label} onError={failed} />
            )}
          </span>
        )}
      </span>
      {viewing && src && !error && kind === 'image' ? (
        <PicturePreview name={label} src={src} onClose={closePicture} />
      ) : null}
      {menu.menu}
    </>
  );
}
