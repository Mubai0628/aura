import { expect, test } from '@playwright/test';
import { mkdir, mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { armReadOnlyWrite } from './s06/setup';
import { finished, launch } from './s06/harness';
import { writeProvider } from './s06-file-write-provider.mjs';

// In the real window with the real Core; only the model is a local script.
// The first message of a new conversation goes from the composer to its place in the
// conversation, and stands still when the conversation takes over.

const WORDS = '帮我看看这个项目';

interface Frame {
  at: number;
  /** Where the message's words start; null while they are not on the page. */
  x: number | null;
  y: number | null;
  /** The message still belongs to the new session's page. */
  leaving: boolean;
}

// eslint-disable-next-line no-empty-pattern -- real Electron/Core in TEMP; scripted loopback model only.
test('the first message goes from the composer to its place without a jump', async ({}, info) => {
  test.setTimeout(180_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-l22-first-'));
  await info.attach('isolated-data-root', { body: root, contentType: 'text/plain' });
  const workspace = join(root, 'workspace');
  await mkdir(workspace, { recursive: true });
  const model = await writeProvider({
    path: 'unused.md',
    text: '',
    finalText: '好的。',
    planAction: () => ({ tool: null, arguments: {} }),
  });
  const { app, page } = await launch(root);
  try {
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '项目',
      text: '开始',
    });
    expect(setup.error).toBeUndefined();
    await finished(page, setup.sessionId as string);
    await page.getByRole('button', { name: '在 项目 新建会话' }).click();
    await page.getByRole('button', { name: /选择模型/u }).click();
    await page.getByRole('menuitemradio', { name: /S06/u }).click();
    const field = page.getByRole('textbox', { name: '输入消息' });
    await field.fill(WORDS);
    await expect(page.getByRole('button', { name: '发送消息' })).toBeEnabled();
    const typed = await field.evaluate((element) => {
      const box = element.getBoundingClientRect();
      const style = getComputedStyle(element);
      return {
        x: box.left + parseFloat(style.paddingLeft),
        y: box.top + parseFloat(style.paddingTop),
      };
    });
    const frames = await page.evaluate(
      (words) =>
        new Promise<Frame[]>((done) => {
          const seen: Frame[] = [];
          const start = performance.now();
          // A frame is looked at right after it was painted.
          const painted = new MessageChannel();
          const next = () => requestAnimationFrame(() => painted.port2.postMessage(0));
          const look = () => {
            let box: DOMRect | undefined;
            let said: Element | null = null;
            for (const message of document.querySelectorAll('.agent-user-message')) {
              const texts = document.createTreeWalker(message, NodeFilter.SHOW_TEXT);
              while (texts.nextNode())
                if (texts.currentNode.textContent?.trim() === words) {
                  const line = document.createRange();
                  line.selectNodeContents(texts.currentNode);
                  box = line.getBoundingClientRect();
                  said = message;
                }
            }
            seen.push({
              at: performance.now() - start,
              x: box?.left ?? null,
              y: box?.top ?? null,
              leaving: said?.classList.contains('agent-sending') ?? false,
            });
            if (performance.now() - start < 2_500) next();
            else done(seen);
          };
          painted.port1.onmessage = look;
          next();
          document.querySelector<HTMLButtonElement>('button[aria-label="发送消息"]')!.click();
        }),
      WORDS,
    );
    await page.screenshot({ path: info.outputPath('arrived.png') });
    await writeFile(info.outputPath('frames.json'), JSON.stringify({ typed, frames }));
    const way = frames.filter((frame) => frame.x !== null && frame.y !== null);
    const first = way[0]!;
    // It starts where the words were typed.
    expect(Math.hypot(first.x! - typed.x, first.y! - typed.y)).toBeLessThan(12);
    // It goes up and to the right, never back.
    const last = way.filter((frame) => frame.leaving).at(-1)!;
    expect(last.y!).toBeLessThan(typed.y - 100);
    for (const [index, frame] of way.slice(1).entries())
      if (frame.leaving) expect(frame.y!).toBeLessThanOrEqual(way[index]!.y! + 0.6);
    // The conversation shows it at the same place, without a frame in between.
    const taken = frames.findIndex((frame) => !frame.leaving && frame.x !== null);
    expect(taken).toBeGreaterThan(0);
    expect(frames[taken - 1]!.leaving).toBe(true);
    for (const frame of frames.slice(taken)) {
      expect(Math.abs((frame.x ?? -999) - last.x!)).toBeLessThan(0.5);
      expect(Math.abs((frame.y ?? -999) - last.y!)).toBeLessThan(0.5);
    }
  } finally {
    await app.close();
    await model.close();
  }
});
