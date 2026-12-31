import { act, cleanup, render, screen, fireEvent, within } from '@testing-library/react';
import { expect, test, vi, afterEach } from 'vitest';
import { FileLinkContext } from '../files/file-links';
import { MarkdownBody, MarkdownBlocks } from '../markdown-body';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
function show(text: string) {
  const workspaceMediaUrl = vi.fn(async ({ path }: { path: string }) => ({
    ok: true,
    url: 'aura://app/media/' + path,
  }));
  const readWorkspaceText = vi.fn(async () => ({
    ok: true,
    value: { text: '<button>Example</button>' },
  }));
  const offlinePreview = vi.fn(async () => ({
    ok: true,
    url: 'aura://preview/9a43f8a0-7a50-44a6-af33-21ab1d72491a',
  }));
  vi.stubGlobal('aura', { v1: { workspaceMediaUrl, offlinePreview, readWorkspaceText } });
  render(
    <FileLinkContext.Provider
      value={{ session: 's', workspace: 'w', root: 'D:/one', notify: vi.fn() }}
    >
      <MarkdownBlocks text={text} />
    </FileLinkContext.Provider>,
  );
  return { workspaceMediaUrl, readWorkspaceText, offlinePreview };
}
test('standalone workspace media stay at their paragraphs and do not preload external URLs', async () => {
  const api = show(
    '前文\n\n![草图](images/design.png)\n\n旁白\n\n[样例](out/test.mp3)\n\n[回放](clip.mp4)\n\n备注 [文件](clip2.mp4)\n\n![远程](https://example.org/p.png)\n\n![外部](../a.png)',
  );
  expect(await screen.findByAltText('草图')).toBeTruthy();
  expect([...document.querySelectorAll('img,audio,video')].map((e) => e.tagName)).toEqual([
    'IMG',
    'AUDIO',
    'VIDEO',
  ]);
  expect(document.querySelector('video')?.autoplay).toBe(false);
  expect(api.workspaceMediaUrl).toHaveBeenCalledTimes(3);
  expect(api.workspaceMediaUrl).toHaveBeenCalledWith({
    session_id: 's',
    workspace_id: 'w',
    path: 'images/design.png',
  });
});
test('a local HTML demo opens inline with a scoped read and the toggle reuses its source', async () => {
  const api = show('[交互演示](examples/index.html)');
  const frame = await screen.findByTitle('HTML 离线预览');
  expect(api.readWorkspaceText).toHaveBeenCalledWith(
    expect.objectContaining({
      session_id: 's',
      workspace_id: 'w',
      target: { path: 'examples/index.html' },
    }),
  );
  expect(frame.getAttribute('sandbox')).toBe('allow-scripts');
  expect(api.offlinePreview).toHaveBeenCalledWith('<button>Example</button>');
  const toggle = screen.getByRole('button', { name: '查看 HTML 源码' });
  expect(toggle.querySelector('svg')).toBeTruthy();
  fireEvent.click(toggle);
  expect(screen.getByText('<button>Example</button>')).toBeTruthy();
  expect(screen.getByRole('button', { name: '复制代码' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '返回 HTML 预览' }));
  expect(await screen.findByTitle('HTML 离线预览')).toBeTruthy();
  expect(api.readWorkspaceText).toHaveBeenCalledTimes(1);
});

test('pages wait until nearby, survive a quick scroll back, then release when distant', async () => {
  let notify: (visible: boolean) => void = () => {
    throw new Error('missing observer');
  };
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        notify = (visible) => callback([{ isIntersecting: visible }]);
      }
      observe() {}
      disconnect() {}
    },
  );
  const api = show('[页面](pages/app.htm)');
  expect(api.readWorkspaceText).not.toHaveBeenCalled();
  act(() => notify(true));
  const frame = await screen.findByTitle('HTML 离线预览');
  vi.useFakeTimers();
  act(() => notify(false));
  act(() => vi.advanceTimersByTime(1200));
  act(() => notify(true));
  act(() => vi.advanceTimersByTime(20000));
  expect(screen.queryByTitle('HTML 离线预览')).toBe(frame);
  act(() => notify(false));
  act(() => vi.advanceTimersByTime(20000));
  expect(screen.queryByTitle('HTML 离线预览')).toBeNull();
  expect(api.offlinePreview).toHaveBeenCalledTimes(1);
});

test('a completed HTML fence previews by default and its source is always inert', async () => {
  const page = '<button onclick="foo()">GO</button>';
  const api = show(['前言', '', '```html', page, '```', '', '结论'].join('\n'));
  const frame = await screen.findByTitle('HTML 离线预览');
  expect(api.offlinePreview).toHaveBeenCalledTimes(1);
  expect(frame.getAttribute('referrerpolicy')).toBe('no-referrer');
  expect(document.body.textContent).not.toContain(page);
  fireEvent.click(screen.getByRole('button', { name: '查看 HTML 源码' }));
  expect(document.body.textContent).toContain(page);
  expect(document.querySelector('[onclick]')).toBeNull();
  expect(document.querySelectorAll('.markdown-body p')).toHaveLength(2);
});

test('stream chunks never run partial scripts and the final message gets one preview', async () => {
  const offlinePreview = vi.fn(async () => ({ ok: true, url: 'aura://preview/sample' }));
  vi.stubGlobal('aura', { v1: { offlinePreview } });
  const page = '```html\n<script>foo()';
  const { rerender } = render(<MarkdownBlocks text={page} streaming />);
  rerender(<MarkdownBlocks text={page + '</script>\n```'} streaming />);
  expect(offlinePreview).not.toHaveBeenCalled();
  rerender(<MarkdownBlocks text={page + '</script>\n```'} />);
  expect(await screen.findByTitle('HTML 离线预览')).toBeTruthy();
  expect(offlinePreview).toHaveBeenCalledTimes(1);
  expect(document.querySelector('.markdown-body script')).toBeNull();
});

test('an unavailable preview keeps safe copyable source and a retry', async () => {
  const api = show('```html\n<h1>页面</h1>\n```');
  api.offlinePreview.mockRejectedValueOnce(new Error());
  expect(await screen.findByRole('alert')).toBeTruthy();
  expect(screen.getByText('<h1>页面</h1>')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '重新预览' }));
  expect(await screen.findByTitle('HTML 离线预览')).toBeTruthy();
});

test('a standalone page stays inside one preview and source toggles retain the live frame', async () => {
  const doc = '<!DOCTYPE html><html><body><h1>Demo</h1></body></html>';
  const api = show(doc);
  const frame = await screen.findByTitle('HTML 离线预览');
  fireEvent.click(screen.getByRole('button', { name: '查看 HTML 源码' }));
  expect(frame.hidden).toBe(true);
  expect(document.querySelector('.markdown-body h1')).toBeNull();
  expect(screen.getByText(doc)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '返回 HTML 预览' }));
  expect(frame.hidden).toBe(false);
  expect(api.offlinePreview).toHaveBeenCalledTimes(1);
});

test('reading other Markdown does not auto-run example code', async () => {
  const offlinePreview = vi.fn();
  vi.stubGlobal('aura', { v1: { offlinePreview } });
  render(
    <MarkdownBody className="file-markdown" text={'```html\n<button>Example</button>\n```'} />,
  );
  await act(async () => {
    await Promise.resolve();
  });
  expect(offlinePreview).not.toHaveBeenCalled();
  expect(document.querySelector('.markdown-fence')).toBeTruthy();
});

test('preview uses two compact icons and accepts a height only from its own opaque frame', async () => {
  show('```html\n<button>OK</button>\n```');
  const frame = (await screen.findByTitle('HTML 离线预览')) as HTMLIFrameElement;
  const card = frame.closest<HTMLElement>('.message-demo')!;
  expect(card.querySelectorAll('button svg')).toHaveLength(2);
  expect(screen.getByRole('button', { name: '放大会话区预览' })).toBeTruthy();
  const send = (source: Window | null, height: number, origin = 'null') =>
    window.dispatchEvent(
      new MessageEvent('message', {
        source,
        origin,
        data: { kind: 'aura.preview.height', height },
      }),
    );
  send(window, 190);
  send(frame.contentWindow, 162, 'https://invalid.example');
  send(frame.contentWindow, Infinity);
  expect(card.style.getPropertyValue('--page-height')).toBe('');
  send(frame.contentWindow, 128);
  expect(card.style.getPropertyValue('--page-height')).toBe('128px');
  send(frame.contentWindow, 351);
  expect(card.style.getPropertyValue('--page-height')).toBe('128px');
  Object.defineProperty(frame, 'clientWidth', { value: 460 });
  const resized = (width: number) =>
    window.dispatchEvent(
      new MessageEvent('message', {
        source: frame.contentWindow,
        origin: 'null',
        data: { kind: 'aura.preview.height', width, height: 8100 },
      }),
    );
  resized(820);
  expect(card.style.getPropertyValue('--page-height')).toBe('128px');
  resized(460);
  expect(card.style.getPropertyValue('--page-height')).toBe('640px');
});

test('expansion, code and Escape retain the original sandbox and file read', async () => {
  const api = show('[交互演示](examples/index.html)');
  const frame = await screen.findByTitle('HTML 离线预览');
  fireEvent.click(screen.getByRole('button', { name: '放大会话区预览' }));
  expect(screen.getByRole('button', { name: '还原预览' }).getAttribute('aria-pressed')).toBe(
    'true',
  );
  fireEvent.click(screen.getByRole('button', { name: '查看 HTML 源码' }));
  expect(frame.hidden).toBe(true);
  fireEvent.keyDown(window, { key: 'Escape' });
  expect(screen.getByRole('button', { name: '放大会话区预览' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '返回 HTML 预览' }));
  expect(screen.getByTitle('HTML 离线预览')).toBe(frame);
  expect(api.offlinePreview).toHaveBeenCalledTimes(1);
  expect(api.readWorkspaceText).toHaveBeenCalledTimes(1);
});

test('workspace pictures share the attachment viewer without expanding into the conversation', async () => {
  const api = show('![页面草图](media/picture.png)');
  const thumbnail = await screen.findByAltText('页面草图');
  const trigger = thumbnail.closest('button')!;
  const spot = thumbnail.closest('.message-media');
  fireEvent.click(thumbnail);
  const viewer = screen.getByRole('dialog', { name: '图片预览' });
  expect(spot?.contains(viewer)).toBe(false);
  expect(spot?.querySelector('[popover]')).toBeNull();
  expect(spot?.querySelector('.message-demo-actions')).toBeNull();
  const image = within(viewer).getByRole('img', { name: '页面草图' });
  expect(image.getAttribute('src')).toBe(thumbnail.getAttribute('src'));
  fireEvent.wheel(image, { deltaY: -350, clientX: 60, clientY: 30 });
  expect(image.getAttribute('data-pannable')).toBe('true');
  fireEvent.click(image);
  expect(viewer.isConnected).toBe(true);
  fireEvent.click(viewer);
  expect(viewer.isConnected).toBe(false);
  expect(screen.getByAltText('页面草图')).toBe(thumbnail);
  fireEvent.contextMenu(trigger, { clientX: 10, clientY: 20 });
  fireEvent.click(screen.getByRole('menuitem', { name: '全屏预览' }));
  expect(screen.getByRole('dialog', { name: '图片预览' })).toBeTruthy();
  fireEvent.keyDown(window, { key: 'Escape' });
  expect(screen.queryByRole('dialog', { name: '图片预览' })).toBeNull();
  expect(api.workspaceMediaUrl).toHaveBeenCalledTimes(1);
});

test.each(['clip.mp4', 'still.png', 'tone.wav'])(
  'context menu on %s targets the original path',
  async (path) => {
    const writeClipboard = vi.fn(async () => ({ ok: true, value: { completed: true } }));
    show('[样例](media/' + path + ')');
    Object.assign(window.aura.v1, { writeClipboard });
    const media =
      path === 'still.png'
        ? await screen.findByAltText('样例')
        : await screen.findByLabelText('样例');
    fireEvent.contextMenu(media, { clientX: 32, clientY: 48 });
    expect(screen.getByRole('menuitem', { name: '在侧边栏打开' })).toBeTruthy();
    expect(!!screen.queryByRole('menuitem', { name: '放大会话区预览' })).toBe(
      media instanceof HTMLVideoElement,
    );
    expect(!!screen.queryByRole('menuitem', { name: '全屏预览' })).toBe(
      media instanceof HTMLImageElement,
    );
    if (media instanceof HTMLMediaElement) {
      expect(screen.getByRole('menuitem', { name: '播放' })).toBeTruthy();
    }
    fireEvent.click(screen.getByRole('menuitem', { name: '复制相对路径' }));
    expect(writeClipboard).toHaveBeenCalledWith({ text: 'media/' + path });
  },
);

test('quickly passing many previews bounds the number of distant frames', async () => {
  const observers = new Map<Element, (near: boolean) => void>();
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      node?: Element;
      callback: (entries: { isIntersecting: boolean }[]) => void;
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        this.callback = callback;
      }
      observe(node: Element) {
        this.node = node;
        observers.set(node, (near) => this.callback([{ isIntersecting: near }]));
      }
      disconnect() {
        if (this.node) observers.delete(this.node);
      }
    },
  );
  const api = show(
    Array.from({ length: 6 }, (_, i) => '[演示](pages/' + i + '.html)').join('\n\n'),
  );
  expect(observers.size).toBe(6);
  act(() => {
    for (const signal of observers.values()) signal(true);
  });
  expect((await screen.findAllByTitle('HTML 离线预览')).length).toBe(6);
  vi.useFakeTimers();
  act(() => {
    for (const signal of observers.values()) signal(false);
  });
  expect(screen.queryAllByTitle('HTML 离线预览')).toHaveLength(4);
  expect(api.readWorkspaceText).toHaveBeenCalledTimes(6);
  act(() => vi.advanceTimersByTime(20000));
  expect(screen.queryAllByTitle('HTML 离线预览')).toHaveLength(0);
});

test('a preview only accepts proximity from its own frame, including moves from outside the page', async () => {
  show('```html\n<button>OK</button>\n```');
  const frame = (await screen.findByTitle('HTML 离线预览')) as HTMLIFrameElement;
  const host = frame.parentElement!;
  const near = (source: Window | null, value: boolean, origin = 'null') =>
    window.dispatchEvent(
      new MessageEvent('message', {
        source,
        origin,
        data: { kind: 'aura.preview.near', near: value },
      }),
    );
  near(window, true);
  near(frame.contentWindow, true, 'https://invalid.example');
  expect(host.hasAttribute('data-actions-near')).toBe(false);
  near(frame.contentWindow, true);
  expect(host.hasAttribute('data-actions-near')).toBe(true);
  fireEvent.pointerMove(document.body);
  expect(host.hasAttribute('data-actions-near')).toBe(false);
  near(frame.contentWindow, true);
  near(frame.contentWindow, false);
  expect(host.hasAttribute('data-actions-near')).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: '查看 HTML 源码' }));
  near(frame.contentWindow, true);
  expect(host.hasAttribute('data-actions-near')).toBe(false);
});
