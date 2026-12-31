import { expect, test, type Locator } from '@playwright/test';
import { copyFile, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { contrast } from './color-contrast';
import { selectFixtureNight } from './fixture-night';
import { launch, finished } from './s06/harness';
import { armReadOnlyWrite } from './s06/setup';
import { writeProvider } from './s06-file-write-provider.mjs';

// At high zoom any part of an image, including pure white or black,
// can fill the region behind the viewer's close control.
async function closeContrast(button: Locator) {
  const { ink, background } = await button.evaluate((e) => ({
    ink: getComputedStyle(e).color,
    background: getComputedStyle(e).backgroundColor,
  }));
  const [red, green, blue, alpha = 1] = background.match(/[\d.]+/gu)!.map(Number);
  const ratios = [0, 255].map((under) => {
    const mixed = [red!, green!, blue!].map((channel) =>
      Math.round(channel * alpha + under * (1 - alpha)),
    );
    return contrast(ink, 'rgb(' + mixed.join(',') + ')');
  });
  console.log('close_control', JSON.stringify({ ink, background, ratios }));
  expect
    .soft(Math.min(...ratios), 'close remains visible over the image')
    .toBeGreaterThanOrEqual(3);
}

// eslint-disable-next-line no-empty-pattern -- actual Electron, Core and workspace image, scripted model.
test('workspace pictures open over the entire window and leave the reading position intact', async ({}, info) => {
  test.setTimeout(120000);
  const root = await mkdtemp(join(tmpdir(), 'aura-workspace-image-'));
  const workspace = join(root, 'ws');
  let current: Awaited<ReturnType<typeof launch>> | undefined;
  let model: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    await mkdir(workspace);
    await copyFile(
      join(import.meta.dirname, '../../../resources/app-icon/aura-logo.png'),
      join(workspace, 'sample.png'),
    );
    await writeFile(join(workspace, 'notes.txt'), '只展示工作区的示例图片。');
    model = await writeProvider({
      path: 'unused',
      text: '',
      finalText: [
        '## 设计预览',
        '![示例标志](sample.png)',
        '请核对展示比例。',
        '内容说明。\n\n'.repeat(18),
      ].join('\n\n'),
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
    const capture = async (name: string) => {
      const bytes = await app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(bytes));
    };
    await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(1230, 820),
    );
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '工作区插图',
      text: '预览图片。',
    });
    expect(setup.error).toBeUndefined();
    await page.locator('.session-row').first().click();
    await finished(page, setup.sessionId as string);
    const picture = page.locator('.agent-final-report .message-image-open');
    const viewer = page.getByRole('dialog', { name: '图片预览' });
    const image = viewer.getByRole('img', { name: '示例标志' });
    const view = page.locator('.conversation-scroll');
    const position = () => view.evaluate((e) => e.scrollTop);
    await picture.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    await expect
      .poll(() => picture.locator('img').evaluate((e: HTMLImageElement) => e.naturalWidth))
      .toBe(1254);
    await picture.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    const initial = await position();
    const original = await picture.boundingBox();
    await picture.click();
    await expect(viewer).toBeVisible({ timeout: 5000 });
    const close = viewer.getByRole('button', { name: '关闭图片预览' });
    await expect(close).toBeFocused();
    const bounds = await viewer.evaluate((e) => {
      const r = e.getBoundingClientRect();
      return {
        x: r.x,
        y: r.y,
        w: r.width,
        h: r.height,
        window: [innerWidth, innerHeight],
        modal: e.matches(':modal'),
      };
    });
    expect(bounds.x).toBe(0);
    expect(bounds.y).toBe(0);
    expect(bounds.modal).toBe(true);
    expect([Math.round(bounds.w), Math.round(bounds.h)]).toEqual(bounds.window);
    await image.evaluate(async (e: HTMLImageElement) => {
      await e.decode();
      await Promise.all(
        e
          .closest('dialog')!
          .getAnimations({ subtree: true })
          .map((a) => a.finished.catch(() => {})),
      );
    });
    const pixels = () => image.evaluate((e) => e.getBoundingClientRect().width);
    const fitted = await pixels();
    expect(fitted).toBeGreaterThan(original!.width);
    await capture('window-picture');
    await page.mouse.move(bounds.w / 2, bounds.h / 2);
    await page.mouse.wheel(0, -290);
    await expect.poll(pixels).toBeGreaterThan(fitted + 40);
    const zoomed = await pixels();
    await closeContrast(close);
    await capture('window-picture-zoomed');
    expect(
      await close.evaluate((e) => {
        const r = e.getBoundingClientRect();
        return e.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
      }),
    ).toBe(true);
    const left = await image.evaluate((e) => e.getBoundingClientRect().left);
    await page.mouse.down();
    const trace = await image.evaluateHandle((img) => {
      const sample = { frames: [] as number[], changes: 0, id: 0 };
      let transform = getComputedStyle(img).transform;
      const frame = (time: number) => {
        sample.frames.push(time);
        const next = getComputedStyle(img).transform;
        if (transform !== next) sample.changes++;
        transform = next;
        sample.id = requestAnimationFrame(frame);
      };
      sample.id = requestAnimationFrame(frame);
      return sample;
    });
    await page.mouse.move(bounds.w / 2 + 170, bounds.h / 2 + 86, { steps: 72 });
    await page.mouse.up();
    const motion = await trace.evaluate(({ id, changes, frames }) => {
      cancelAnimationFrame(id);
      const intervals = frames
        .slice(1)
        .map((t, i) => t - frames[i]!)
        .sort((a, b) => a - b);
      return {
        frames: intervals.length,
        changes,
        p95: intervals[Math.floor(intervals.length * 0.95)],
        max: intervals.at(-1),
      };
    });
    console.log('drag_motion', JSON.stringify(motion));
    await trace.dispose();
    expect(motion.changes).toBeGreaterThan(1);
    await expect
      .poll(() => image.evaluate((e) => e.getBoundingClientRect().left))
      .toBeGreaterThan(left + 45);
    await image.dblclick();
    await expect.poll(pixels).toBeCloseTo(fitted, 0);
    await page.mouse.wheel(0, 242);
    await expect.poll(pixels).toBeLessThan(fitted - 25);
    const smaller = await pixels();
    await image.click();
    await expect(viewer).toBeVisible();
    await page.mouse.click(22, 24);
    await expect(viewer).toHaveCount(0);
    await expect(picture).toBeFocused();
    expect(await position()).toBeCloseTo(initial, 0);
    await picture.click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: '放大会话区预览' })).toHaveCount(0);
    await page.getByRole('menuitem', { name: '全屏预览' }).click();
    await expect(viewer).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(viewer).toHaveCount(0);
    await expect(picture).toBeFocused();
    await page.keyboard.press('Enter');
    await viewer.getByRole('button', { name: '关闭图片预览' }).click();
    await expect(viewer).toHaveCount(0);
    expect(await position()).toBeCloseTo(initial, 0);
    await expect(picture).toBeFocused();
    expect(await picture.boundingBox()).toEqual(original);
    await capture('window-picture-closed');
    console.log(
      'workspace_picture',
      JSON.stringify({ bounds, fitted, zoomed, smaller, initial, after: await position() }),
    );
    await selectFixtureNight(root, app, page);
    await page.getByRole('button', { name: '返回会话', exact: true }).click();
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await app.evaluate(({ BrowserWindow }) => {
      const win = BrowserWindow.getAllWindows()[0]!;
      win.setContentSize(866, 574);
      win.webContents.setZoomFactor(1.25);
    });
    await picture.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
    await picture.click();
    await expect(close).toBeFocused();
    await image.evaluate(async (e: HTMLImageElement) => e.decode());
    await closeContrast(close);
    const small = await viewer.evaluate((e) => {
      const picture = e.querySelector('img')!.getBoundingClientRect();
      const controls = e.querySelector('button')!.getBoundingClientRect();
      return {
        inView:
          picture.left >= 0 &&
          picture.top >= 0 &&
          picture.right <= innerWidth &&
          picture.bottom <= innerHeight &&
          controls.right <= innerWidth &&
          controls.top >= 0,
        dimensions: [innerWidth, innerHeight],
        motion: getComputedStyle(e).animationName,
        zoom: devicePixelRatio,
      };
    });
    console.log('compact_picture', JSON.stringify(small));
    expect(small.inView).toBe(true);
    expect(small.motion).toBe('none');
    await capture('window-picture-night');
    await close.click();
    await expect(picture).toBeFocused();
    expect(model.errors).toEqual([]);
  } finally {
    await current?.app.close();
    await model?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
});
