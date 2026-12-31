import type { IpcMain, WebContents } from 'electron';
import type { BrowserPages, PageContents } from '../pages.js';
import type { SavedTab } from './records.js';

const channel = 'aura:private:v1:browser-position';
const valid = (position: unknown): position is number =>
  Number.isSafeInteger(position) && Number(position) >= 0 && Number(position) <= 100_000_000;

export function trackPosition(
  ipc: IpcMain,
  pages: BrowserPages,
  update: (session: string, page: string, x: number, y: number) => void,
) {
  ipc.on(channel, (event, x: unknown, y: unknown) => {
    const view = event.sender;
    if (view.isDestroyed() || view.mainFrame !== event.senderFrame || !valid(x) || !valid(y))
      return;
    const owner = pages.owner(view.id);
    if (owner) update(owner.sessionId, owner.pageId, x, y);
  });
}
export function sendPosition(page: PageContents, tab: SavedTab, url: string) {
  if (tab.x === 0 && tab.y === 0) return;
  const contents = page as unknown as WebContents;
  const { x, y } = tab;
  contents.once('dom-ready', () => {
    if (!contents.isDestroyed() && contents.getURL() === url)
      contents.mainFrame.send(channel, { x, y, url });
  });
}
export async function samplePosition(contents: PageContents) {
  const view = contents as unknown as WebContents;
  if (view.isDestroyed() || view.isLoading()) return;
  const url = view.getURL();
  const answer: unknown = await view.executeJavaScriptInIsolatedWorld(1008, [
    { code: '[Math.round(scrollX), Math.round(scrollY)]' },
  ]);
  if (
    Array.isArray(answer) &&
    valid(answer[0]) &&
    valid(answer[1]) &&
    !view.isDestroyed() &&
    url === view.getURL()
  )
    return { x: answer[0], y: answer[1] };
  return undefined;
}
