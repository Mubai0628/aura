import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { armReadOnlyWrite } from './s06/setup';
import { finished, launch, pending, submit } from './s06/harness';
import { writeProvider, type ProviderRequest } from './s06-file-write-provider.mjs';

// In the real window with the real Core; only the model is a local script.
// A card that comes onto the dock, or leaves it, takes the conversation with it: what is read
// travels there instead of jumping by the card's height.

interface Frame {
  at: number;
  /** Where the newest message stands. */
  y: number;
  card: boolean;
}

/** Looks at every painted frame until `stop` is called. */
async function watch(page: Page) {
  await page.evaluate(() => {
    const seen: Frame[] = [];
    let on = true;
    const start = performance.now();
    const painted = new MessageChannel();
    const next = () => requestAnimationFrame(() => painted.port2.postMessage(0));
    painted.port1.onmessage = () => {
      const message = [...document.querySelectorAll('.agent-turn .agent-user-message')].at(-1);
      seen.push({
        at: performance.now() - start,
        y: message?.getBoundingClientRect().top ?? 0,
        card: document.querySelector('.dock-card') !== null,
      });
      if (on) next();
    };
    next();
    Object.assign(window, {
      framesSeen: () => {
        on = false;
        return seen;
      },
    });
  });
  return () =>
    page.evaluate(() => (window as unknown as { framesSeen: () => Frame[] }).framesSeen());
}

/**
 * The longest way the message went between two painted frames. React can change the page between a
 * frame's painting and the look at it; such a place, left again by the next frame, was never seen.
 */
const longestStep = (frames: Frame[]) => {
  const ways = frames
    .map(({ y }) => y)
    .filter((y, index, all) => {
      const [before, after] = [all[index - 1], all[index + 1]];
      return (
        before === undefined ||
        after === undefined ||
        Math.abs(after - before) > 3 ||
        Math.abs(y - before) < 24
      );
    });
  return Math.max(...ways.slice(1).map((y, index) => Math.abs(y - ways[index]!)));
};

// eslint-disable-next-line no-empty-pattern -- real Electron/Core in TEMP; scripted loopback model only.
test('the conversation travels with a card that comes onto the dock and leaves it', async ({}, info) => {
  test.setTimeout(180_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-l22-dock-'));
  await info.attach('isolated-data-root', { body: root, contentType: 'text/plain' });
  const workspace = join(root, 'workspace');
  await mkdir(workspace, { recursive: true });
  const model = await writeProvider({
    path: 'notes.md',
    text: '说明\n',
    finalText: '好的。',
    planAction: (request: ProviderRequest) =>
      JSON.stringify(request.messages).includes('现在写入') && request.step === 0
        ? {
            tool: 'fs.write',
            arguments: { path: 'notes.md', text: '说明\n', expected: { expected_kind: 'absent' } },
          }
        : { tool: null, arguments: {} },
  });
  const { app, page } = await launch(root);
  try {
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '项目',
      text: Array.from({ length: 60 }, (_, line) => `第 ${line + 1} 点`).join('\n\n'),
    });
    expect(setup.error).toBeUndefined();
    const session = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await finished(page, session);

    const come = await watch(page);
    await submit(page, session, '现在写入');
    await pending(page, session);
    const card = page.getByRole('region', { name: '当前任务审批' });
    await expect(card).toBeVisible();
    await page.waitForTimeout(900);
    const coming = await come();
    const height = (await card.boundingBox())!.height;

    const go = await watch(page);
    await card.getByRole('button', { name: '仅此一次' }).click();
    await expect(card).toHaveCount(0);
    await page.waitForTimeout(700);
    const going = await go();
    await writeFile(info.outputPath('frames.json'), JSON.stringify({ height, coming, going }));

    const shown = coming.slice(coming.findIndex((frame) => frame.card));
    expect(shown[0]!.y - shown.at(-1)!.y).toBeGreaterThan(height * 0.8);
    expect(longestStep(shown)).toBeLessThan(height * 0.45);
    const left = going.slice(Math.max(0, going.findIndex((frame) => !frame.card) - 1));
    expect(longestStep(left)).toBeLessThan(height * 0.45);
    // It ends at its end, and nothing offers a way back to it.
    await expect(page.getByRole('button', { name: '回到最新消息' })).toHaveCount(0);
  } finally {
    await app.close();
    await model.close();
  }
});
