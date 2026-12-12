import { randomUUID } from 'node:crypto';
import type { Session, WebContents } from 'electron';
import { PREVIEW_LIMIT, isPreviewUrl, type PreviewResult } from '../shared/offline-preview.js';

// No app scripts or preload in this opaque-origin frame. Disable APIs that can
// open a connection or a picker outside the normal fetch path before page JS.
const bootstrap = `<!doctype html><meta charset="utf-8"><meta name="referrer" content="no-referrer"><style>:where(html){min-height:100%}</style><script>
(() => {
  const deny = (object,key) => {if (key in object) Object.defineProperty(object,key,{value:undefined,writable:false,configurable:false})};
  for (const name of ['RTCPeerConnection','webkitRTCPeerConnection','WebTransport','open','showOpenFilePicker','showDirectoryPicker','showSaveFilePicker','Worker','SharedWorker','BroadcastChannel','Notification']) deny(window,name);
  deny(HTMLInputElement.prototype,'showPicker');
  for (const type of ['drop','dragover','paste','dragstart']) window.addEventListener(type,e=>{e.stopImmediatePropagation();e.preventDefault()},true);
  const preventExit=e=>{
    for(const el of e.composedPath()){
      if(el instanceof HTMLInputElement && el.type==='file')e.preventDefault();
      if((el instanceof HTMLAnchorElement||el instanceof HTMLAreaElement||el instanceof SVGAElement)&&
        !el.getAttribute('href')?.startsWith('#'))e.preventDefault();
    }
  };
  // A new line wrap may need a new height. Never feed height changes back
  // into the measurement or transmit pointer coordinates to the host.
  let measuredWidth, near, lastTime = -Infinity, lastX, lastY;
  const measure=()=>{
    const body=document.body;
    if(!body || !innerWidth || measuredWidth===innerWidth)return;
    measuredWidth=innerWidth;
    const rect=body.getBoundingClientRect();
    const height=Math.ceil(Math.max(rect.bottom,rect.top+body.scrollHeight)+(parseFloat(getComputedStyle(body).marginBottom)||0));
    if(height>0)parent.postMessage({kind:'aura.preview.height',height,width:innerWidth},'*');
  };
  window.addEventListener('load',()=>{
    requestAnimationFrame(measure);
    window.addEventListener('resize',measure);
  },{once:true});
  window.addEventListener('pointerout',event=>{
    if(event.relatedTarget===null)near=undefined;
  },true);
  const proximity=event=>{
    if(!event.isTrusted || event.pointerType==='touch')return;
    const next=innerWidth-event.clientX<=88 && event.clientY<=54;
    // A single large pointer jump can cross a host control without sending
    // pointerout to this frame. Resynchronise on re-entry, not on every pixel.
    const continuous=event.timeStamp-lastTime<64 &&
      Math.abs(event.clientX-lastX)<24 && Math.abs(event.clientY-lastY)<20;
    lastTime=event.timeStamp; lastX=event.clientX; lastY=event.clientY;
    if(near===next && continuous)return;
    near=next;
    parent.postMessage({kind:'aura.preview.near',near},'*');
  };
  window.addEventListener('pointerover',proximity,true);
  window.addEventListener('pointermove',proximity,true);
  window.addEventListener('keydown',event=>{
    if(event.isTrusted && event.key==='Escape')parent.postMessage({kind:'aura.preview.escape'},'*');
  },true);
  window.addEventListener('click',preventExit,true);
  window.addEventListener('auxclick',preventExit,true);
  window.addEventListener('keydown',e=>{if(e.target instanceof HTMLInputElement && e.target.type==='file')e.preventDefault()},true);
})();
</script>`;
const policy = [
  'sandbox allow-scripts',
  "default-src 'none'",
  "script-src 'unsafe-inline'",
  "style-src 'unsafe-inline'",
  'img-src data: blob:',
  'media-src data: blob:',
  'font-src data:',
  "connect-src 'none'",
  "object-src 'none'",
  "frame-src 'none'",
  "worker-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  'frame-ancestors aura://app http://127.0.0.1:5175',
].join('; ');

export class OfflinePreviews {
  private readonly pages = new Map<string, string>();

  issue(html: unknown): PreviewResult {
    if (typeof html !== 'string' || !html.trim() || Buffer.byteLength(html) > PREVIEW_LIMIT)
      return { ok: false, message: '请使用 512 KiB 以内的单页 HTML。' };
    if (this.pages.size >= 8) return { ok: false, message: '打开的预览较多，请稍后重试。' };
    const url = 'aura://preview/' + randomUUID();
    this.pages.set(url, html);
    setTimeout(() => this.pages.delete(url), 15000).unref();
    return { ok: true, url };
  }

  // Consume a single short-lived URL, never a path or network address.
  serve(request: Request): Response {
    const html = this.pages.get(request.url);
    if (!html || request.method !== 'GET') return new Response(null, { status: 404 });
    this.pages.delete(request.url);
    return new Response(bootstrap + html, {
      headers: {
        'Content-Type': 'text/html; charset=utf-8',
        'Content-Security-Policy': policy,
        'Cache-Control': 'no-store',
        'X-Content-Type-Options': 'nosniff',
        'Referrer-Policy': 'no-referrer',
        'X-DNS-Prefetch-Control': 'off',
        'Permissions-Policy':
          'camera=(), microphone=(), geolocation=(), display-capture=(), clipboard-read=(), clipboard-write=(), usb=(), serial=(), payment=(), fullscreen=()',
      },
    });
  }

  guard(contents: WebContents) {
    contents.on('will-frame-navigate', (event) => {
      if (!event.isMainFrame && !this.pages.has(event.url)) event.preventDefault();
    });
    contents.on('did-start-navigation', (event) => {
      if (event.isMainFrame && !event.isSameDocument) this.pages.clear();
    });
  }

  isolate(session: Session, current: () => WebContents | undefined) {
    session.webRequest.onBeforeRequest((details, done) => {
      const frame = details.frame;
      const preview = isPreviewUrl(details.url);
      // Navigations bypass connect-src. Only the top frame may create
      // a fresh preview, and a loaded child never fetches subresources.
      if (preview || details.resourceType === 'subFrame') {
        done({
          cancel: !(
            preview &&
            details.resourceType === 'subFrame' &&
            details.webContentsId === current()?.id &&
            this.pages.has(details.url)
          ),
        });
        return;
      }
      done({
        cancel:
          !!frame &&
          (isPreviewUrl(frame.url) ||
            (frame.parent !== null && details.webContentsId === current()?.id)),
      });
    });
  }
}
