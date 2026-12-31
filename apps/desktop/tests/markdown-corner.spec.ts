import { expect, test, type Locator } from '@playwright/test';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { copiedThroughMain, stubMainClipboard } from './l10-12/main-clipboard';
import { launch, finished } from './s06/harness';
import { armReadOnlyWrite } from './s06/setup';
import { writeProvider } from './s06-file-write-provider.mjs';

const lines = Array.from(
  { length: 64 },
  (_, index) => index + 1 + '  核对记录 · ' + '右侧仍然是可阅读和选择的原始文字。'.repeat(6),
);
const source = lines.join('\n');
const fence = (name: string, content: string) => ['```' + name, content, '```'].join('\n');
const html =
  '<!doctype html>\n<html><body><p>展示报告</p>\n<!--\n' + source + '\n-->\n</body></html>';
const reply = [
  '## 工作记录',
  fence('text', source),
  '以下为同一段文字的不同标记。',
  fence('plaintext', '纯文本段落'),
  fence('txt', '文本记录'),
  fence('', '未指定语言'),
  fence('ts', 'const finished = true;'),
  fence('html', html),
  '核对结束。',
].join('\n\n');

async function layout(content: Locator, actionsSelector: string) {
  return content.evaluate((text, selector) => {
    if (!(text instanceof HTMLElement)) throw new Error('Expected the HTML code scroller');
    const host = text.closest<HTMLElement>('.markdown-fence, .message-preview')!;
    const actions = host.querySelector<HTMLElement>(selector)!;
    const frame = host.getBoundingClientRect();
    const body = text.getBoundingClientRect();
    const box = actions.getBoundingClientRect();
    const style = getComputedStyle(text);
    return {
      language: text.parentElement?.dataset.language,
      width: body.width,
      height: body.height,
      gap: frame.right - host.clientLeft - body.right,
      inlinePadding: [parseFloat(style.paddingLeft), parseFloat(style.paddingRight)],
      scrollWidth: text.scrollWidth,
      scrollHeight: text.scrollHeight,
      rail: text.offsetWidth - text.clientWidth,
      controlRight: box.right - body.left,
      controlTop: box.top - body.top,
      overScrollbar: box.right - (body.left + text.clientLeft + text.clientWidth),
      position: getComputedStyle(actions).position,
      opacity: Number(getComputedStyle(actions).opacity),
      fade: parseFloat(getComputedStyle(actions).transitionDuration),
      centerX: box.left + box.width / 2,
      centerY: box.top + box.height / 2,
      left: body.left,
      top: body.top,
    };
  }, actionsSelector);
}
const assertOverlay = (row: Awaited<ReturnType<typeof layout>>) => {
  expect.soft(row.position).toBe('absolute');
  expect.soft(Math.abs(row.gap), 'no unused column beside the scrollbar').toBeLessThanOrEqual(1);
  expect
    .soft(row.inlinePadding[1], 'no extra end padding for the tools')
    .toBe(row.inlinePadding[0]);
  expect
    .soft(row.overScrollbar, 'controls leave the vertical scrollbar draggable')
    .toBeLessThanOrEqual(0);
  expect.soft(row.controlTop).toBeLessThan(9);
};
const alpha = (action: Locator) => action.evaluate((e) => Number(getComputedStyle(e).opacity));

// eslint-disable-next-line no-empty-pattern -- isolated Electron and Core with a local scripted response.
test('long text and HTML source keep all of the reading area under their corner actions', async ({}, info) => {
  test.setTimeout(150000);
  const root = await mkdtemp(join(tmpdir(), 'aura-corner-'));
  const workspace = join(root, 'workspace');
  let current: Awaited<ReturnType<typeof launch>> | undefined;
  let model: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    await mkdir(workspace);
    await writeFile(join(workspace, 'notes.txt'), '合成演示文稿');
    model = await writeProvider({
      path: 'unused',
      text: '',
      finalText: reply,
      planAction: (request) =>
        request.step === 0
          ? {
              tool: 'fs.read',
              arguments: {
                path: 'notes.txt',
                range: { range_kind: 'full' },
                explicit_encoding: null,
              },
            }
          : { tool: null, arguments: {} },
    });
    current = await launch(root);
    const { app, page } = current;
    await stubMainClipboard(app);
    const capture = async (name: string) => {
      const png = await app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(png));
    };
    await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(1040, 910),
    );
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '文本核对',
      text: '显示文字和预览。',
    });
    expect(setup.error).toBeUndefined();
    await page.locator('.session-row').first().click();
    await finished(page, setup.sessionId as string);
    const closePanel = page.getByRole('button', { name: '关闭右侧边栏' });
    if (await closePanel.isVisible()) {
      await closePanel.click();
      await expect(closePanel).toBeHidden();
    }
    const rows = page.locator('.agent-final-report .markdown-fence');
    await expect(rows).toHaveCount(5);
    const first = rows.first();
    const body = first.locator('[data-streamdown="code-block-body"]');
    const button = first.getByRole('button', { name: '复制代码', exact: true });
    const selector = ':scope > .icon-button';
    const control = first.locator(selector);
    await first.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    await page.mouse.move(30, 45);
    await expect.poll(() => alpha(control)).toBeLessThan(0.6);
    await first.evaluate(async (e) => {
      await document.fonts.ready;
      for (let i = 0, stable = 0, x = -1; i < 120; i++) {
        await new Promise(requestAnimationFrame);
        const next = e.getBoundingClientRect().right;
        stable = next === x ? stable + 1 : 0;
        x = next;
        if (stable >= 5) return;
      }
      throw new Error('text panel did not settle');
    });
    const initial = await layout(body, selector);
    console.log('markdown_corner', JSON.stringify(initial));
    await capture('text-rest');
    assertOverlay(initial);
    expect(initial.opacity).toBeGreaterThan(0);
    expect(initial.fade).toBeGreaterThan(0);
    expect(initial.scrollHeight).toBeGreaterThan(initial.height);
    expect(initial.scrollWidth).toBeGreaterThan(initial.width);
    await page.mouse.move(initial.centerX - 29, initial.centerY);
    await expect.poll(() => alpha(control)).toBe(1);
    await capture('text-near');
    await button.click();
    await expect.poll(() => copiedThroughMain(app)).toEqual([source]);
    await page.mouse.move(initial.left + 24, initial.top + 62);
    await expect.poll(() => alpha(control)).toBe(initial.opacity);
    await page.mouse.click(initial.left + 24, initial.top + 62);
    await page.mouse.move(initial.centerX, initial.centerY);
    await expect.poll(() => alpha(control)).toBe(1);
    await page.mouse.move(initial.left + 80, initial.top + 150);
    await expect.poll(() => alpha(control)).toBe(initial.opacity);
    // Select through the former blank column. The overlay must not steal a drag.
    await page.mouse.move(initial.left + 16, initial.top + 53);
    await page.mouse.down();
    const lastX = initial.left + initial.width - initial.rail - 2;
    await page.mouse.move(lastX, initial.top + 53, { steps: 12 });
    await page.mouse.move(lastX - 1, initial.top + 53);
    await page.mouse.up();
    const endGap = await body.evaluate((e) => {
      const s = window.getSelection();
      if (!s?.rangeCount || s.isCollapsed || !e.contains(s.focusNode)) return null;
      const right = s.getRangeAt(0).getBoundingClientRect().right;
      s.removeAllRanges();
      return e.getBoundingClientRect().right - right;
    });
    expect(endGap).not.toBeNull();
    // The old scrollbar started at least 32 px before the end of the panel.
    // Selection endpoints snap to character boundaries.
    expect(endGap!).toBeLessThan(32);
    // Verify both axes on the original native scroller and the fixed overlay above it.
    if (initial.rail > 0) {
      const x = initial.left + initial.width - initial.rail / 2;
      await page.mouse.move(x, initial.top + 26);
      await page.mouse.down();
      await page.mouse.move(x, initial.top + 90, { steps: 10 });
      await page.mouse.up();
      await expect.poll(() => body.evaluate((e) => e.scrollTop)).toBeGreaterThan(0);
    }
    await body.evaluate((e) => {
      e.scrollTop = e.scrollHeight;
      e.scrollLeft = e.scrollWidth;
    });
    await expect.poll(() => body.evaluate((e) => e.scrollLeft > 0 && e.scrollTop > 0)).toBe(true);
    const after = await layout(body, selector);
    for (const key of [
      'width',
      'height',
      'controlTop',
      'controlRight',
      'scrollWidth',
      'scrollHeight',
    ] as const)
      expect(after[key]).toBeCloseTo(initial[key], 0);
    await capture('text-scrolled');
    for (let index = 1; index < 5; index++) {
      const row = rows.nth(index);
      const block = row.locator('[data-streamdown="code-block-body"]');
      assertOverlay(await layout(block, selector));
      if (index < 4)
        await expect(row.locator('[data-streamdown="code-block-header"]')).toBeHidden();
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    // Global reduced motion uses 0.01 ms so completion events still fire.
    expect((await layout(body, selector)).fade).toBeLessThanOrEqual(0.00001);
    await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(790, 710),
    );
    await expect.poll(() => page.evaluate(() => innerWidth)).toBeLessThan(960);
    await first.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    const compact = await layout(body, selector);
    assertOverlay(compact);
    console.log('markdown_compact', JSON.stringify(compact));
    const demo = page.locator('.agent-final-report .message-demo');
    await demo.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    const toggle = demo.getByRole('button', { name: '查看 HTML 源码' });
    await expect(toggle).toBeVisible();
    const toggleOffset = (item: Locator) =>
      item.evaluate(
        (e) =>
          e.closest('.message-preview')!.getBoundingClientRect().right -
          e.getBoundingClientRect().right,
      );
    const previewOffset = await toggleOffset(toggle);
    await toggle.click();
    const code = demo.locator('.message-demo-source');
    await expect(code).toBeVisible();
    const bar = demo.locator('.message-demo-actions');
    await page.mouse.move(25, 45);
    await expect.poll(() => alpha(bar)).toBeLessThan(0.6);
    const raw = await layout(code, '.message-demo-actions');
    console.log('html_source_corner', JSON.stringify(raw));
    await capture('source-rest');
    assertOverlay(raw);
    await demo.getByRole('button', { name: '复制代码' }).click();
    await expect.poll(() => copiedThroughMain(app)).toEqual([source, html]);
    await page.mouse.move(25, 45);
    await expect.poll(() => alpha(bar)).toBeLessThan(0.6);
    const back = demo.getByRole('button', { name: '返回 HTML 预览' });
    expect
      .soft(await toggleOffset(back), 'toggle stays under pointer')
      .toBeCloseTo(previewOffset, 0);
    await back.click();
    await expect(toggle).toBeVisible();
    expect(await toggleOffset(toggle)).toBeCloseTo(previewOffset, 0);
    await expect(demo.getByTitle('HTML 离线预览')).toBeVisible();
    expect(model.errors).toEqual([]);
  } finally {
    await current?.app.close();
    await model?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
});
