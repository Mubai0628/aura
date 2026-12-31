import { expect, test, type Locator, type Page } from '@playwright/test';
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { launch } from './s06/harness';

const repo = resolve(import.meta.dirname, '../../..');
const TOPICS = ['灯塔', '风筝', '茶园', '船坞'];
const EACH = 6;
const note = (n: number) => `mem_${String(n + 1).padStart(26, '0')}`;

/**
 * Notes in four topics, each around one that the others of its topic name. Those four are linked
 * one to the next.
 */
async function seed(folder: string) {
  await mkdir(folder);
  const sample = await readFile(
    join(repo, 'fixtures/memory/samples/project-a/facts/sunset.md'),
    'utf8',
  );
  const named = (t: number, k: number) =>
    k > 0 ? [note(t * EACH)] : t > 0 ? [note((t - 1) * EACH)] : [];
  for (const [t, topic] of TOPICS.entries())
    for (let k = 0; k < EACH; k++)
      await writeFile(
        join(folder, `note-${t}-${k}.md`),
        sample
          .replace(/id: "[^"]+"/u, `id: "${note(t * EACH + k)}"`)
          .replace('scope: "project"', 'scope: "global"')
          .replace('status: "archived"', 'status: "active"')
          .replace('related_ids: []', `related_ids: ${JSON.stringify(named(t, k))}`)
          .replace(
            /\n# [\s\S]*/u,
            `\n# ${topic}记录${'甲乙丙丁戊己'[k]}\n合成测试记忆 ${topic}。\n`,
          ),
      );
}

async function memoryPage(page: Page) {
  const nav = page.getByRole('navigation', { name: '设置分类' });
  if (!(await nav.isVisible()))
    await page.getByRole('button', { name: '设置', exact: true }).click();
  await nav.getByRole('button', { name: '记忆', exact: true }).click();
  const canvas = page.getByRole('application', { name: '记忆画布' });
  await expect(canvas).toBeVisible();
  await expect(page.locator('.memory-stage')).not.toHaveAttribute('aria-busy', 'true');
  await expect(page.getByText('24', { exact: true })).toBeVisible();
  await expect(page.getByText('关联还在计算，部分线和圆待更新')).toHaveCount(0);
  return canvas;
}

/** The picture on the canvas once it has stopped moving. */
async function picture(page: Page) {
  const canvas = page.getByRole('application', { name: '记忆画布' });
  const read = () => canvas.evaluate((element: HTMLCanvasElement) => element.toDataURL());
  let before = '';
  let now = await read();
  while (before !== now) {
    await page.waitForTimeout(500);
    [before, now] = [now, await read()];
  }
  return createHash('sha256').update(now).digest('hex');
}

interface Saved {
  readonly x: number;
  readonly y: number;
  readonly pin_revision: number;
  readonly pinned: boolean;
  readonly fixed: boolean;
}

/** The places on disk, by the number of the note. */
async function placesIn(root: string) {
  const manifest = JSON.parse(
    await readFile(join(repo, 'target/aura-dev-runtime/component-manifest.json'), 'utf8'),
  ) as { bundle_namespace: string };
  const ns = createHash('sha256').update(manifest.bundle_namespace).digest('hex').slice(0, 32);
  const file = join(root, 'Local/Aura/namespaces', ns, 'data/memory-canvas-pins.v1.json');
  return async () => {
    const saved = JSON.parse(await readFile(file, 'utf8').catch(() => '{}')) as Record<
      string,
      Saved
    >;
    const of = (n: number) => Object.entries(saved).find(([key]) => key.includes(note(n)))?.[1];
    return Array.from({ length: TOPICS.length * EACH }, (_, n) => of(n));
  };
}

async function open(root: string) {
  const started = await launch(root);
  await started.app.evaluate(({ BrowserWindow }) =>
    BrowserWindow.getAllWindows()[0]!.setSize(1440, 980),
  );
  return started;
}

/** Brings the first topic's main note to the middle of the canvas and says where that is. */
async function findFirst(page: Page) {
  const search = page.getByRole('searchbox', { name: '搜索记忆' });
  await search.fill('灯塔记录甲');
  await expect(page.getByText('1 条', { exact: true })).toBeVisible();
  await search.press('Enter');
  await expect(page.getByRole('complementary', { name: '记忆详情' })).toBeVisible();
  await search.fill('');
  await picture(page);
  const box = (await page.getByRole('application', { name: '记忆画布' }).boundingBox())!;
  return { box, x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

async function drag(page: Page, from: [number, number], to: [number, number], steps = 4) {
  await page.mouse.move(...from);
  await page.mouse.down();
  await page.mouse.move(...to, { steps });
  await page.mouse.up();
}

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core rather than a browser fixture.
test('the menu keeps its shape, quick drags add up, and the page comes back as it was left', async ({}) => {
  test.setTimeout(150_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-feel-'));
  let current;
  try {
    await seed(join(root, 'global-memories'));
    const places = await placesIn(root);
    current = await open(root);
    const { page } = current;
    const opened = await memoryPage(page);
    // The canvas reaches both edges of the page, however wide the window is.
    const wide = async (part: Locator) => Math.round((await part.boundingBox())?.width ?? 0);
    expect(await wide(opened)).toBe(await wide(page.locator('.settings-content')));
    await picture(page);

    // Pressing an item must not move it: that is what brought the scroll bars.
    await page.getByRole('button', { name: '更多' }).click();
    const items = page.getByRole('menuitem');
    const held = (await items.nth(3).boundingBox())!;
    await page.mouse.move(held.x + 40, held.y + held.height / 2);
    await page.mouse.down();
    const menu = await page.locator('.context-menu-items').evaluate((list) => ({
      over: [list.scrollWidth - list.clientWidth, list.scrollHeight - list.clientHeight],
      shadows: [...list.querySelectorAll('button')].map((b) => getComputedStyle(b).boxShadow),
      heights: [...list.querySelectorAll('button')].map((b) => b.offsetHeight),
    }));
    expect(menu.over).toEqual([0, 0]);
    expect(new Set(menu.shadows)).toEqual(new Set(['none']));
    expect(new Set(menu.heights).size).toBe(1);
    await page.mouse.move(700, 900);
    await page.mouse.up();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);

    const canvas = page.getByRole('application', { name: '记忆画布' });
    const { box, x, y } = await findFirst(page);
    const revision = async () => (await places())[0]?.pin_revision;
    for (const step of [0, 1, 2])
      await drag(page, [x + 30 * step, y + 18 * step], [x + 30 * (step + 1), y + 18 * (step + 1)]);
    await expect.poll(revision).toBe(3);
    const first = (await places())[0]!;
    await drag(page, [x + 90, y + 54], [x, y]);
    await expect.poll(revision).toBe(4);
    const last = (await places())[0]!;
    // Three drags out are as long as one drag back.
    expect((first.x - last.x) / (first.y - last.y)).toBeCloseTo(90 / 54, 1);
    await expect(page.locator('.memory-stage').getByRole('alert')).toHaveCount(0);

    // A view of the user's own, with the details and the settings open.
    await page.mouse.move(box.x + 300, box.y + box.height - 60);
    await page.mouse.wheel(0, 120);
    await page.mouse.down();
    await page.mouse.move(box.x + 380, box.y + box.height - 90, { steps: 4 });
    await page.mouse.up();
    await page.getByRole('button', { name: '记忆设置' }).click();
    await page.getByRole('tab', { name: '快捷键' }).click();
    await page.mouse.move(2, 2);
    const left = await picture(page);
    const same = async (on: Page) => {
      await on.mouse.move(2, 2);
      expect(await picture(on)).toBe(left);
      await expect(on.getByRole('tab', { name: '快捷键' })).toHaveAttribute(
        'aria-selected',
        'true',
      );
      await expect(on.getByRole('complementary', { name: '记忆详情' })).toBeVisible();
    };
    await page
      .getByRole('navigation', { name: '设置分类' })
      .getByRole('button', { name: '归档', exact: true })
      .click();
    await expect(canvas).toHaveCount(0);
    await memoryPage(page);
    await same(page);
    await current.app.close();
    current = await open(root);
    await memoryPage(current.page);
    await same(current.page);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core rather than a browser fixture.
test('a pull takes linked notes along, pulling again gets no further, and a fixed note stays', async ({}, info) => {
  test.setTimeout(150_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-pull-'));
  let current;
  try {
    await seed(join(root, 'global-memories'));
    const places = await placesIn(root);
    current = await open(root);
    const { page } = current;
    await memoryPage(page);
    const { x, y } = await findFirst(page);
    const revision = async () => (await places())[0]?.pin_revision;
    // A short drag tells how much of the picture a pixel is.
    await drag(page, [x, y], [x - 20, y]);
    await expect.poll(revision).toBe(1);
    const near = (await places())[0]!;
    await drag(page, [x - 20, y], [x - 40, y]);
    await expect.poll(revision).toBe(2);
    const start = (await places())[0]!;
    const scale = (near.x - start.x) / 20;
    expect(scale).toBeGreaterThan(0.1);
    const hand = ({ x: wx, y: wy }: Saved): [number, number] => [
      x - 40 + (wx - start.x) / scale,
      y + (wy - start.y) / scale,
    ];

    const ends: Saved[] = [];
    for (const pull of [0, 1, 2, 3]) {
      const still = await picture(page);
      await page.mouse.move(...hand(ends.at(-1) ?? start));
      await page.mouse.down();
      await page.mouse.move(x - 440, y + 260, { steps: 12 });
      // Held past the farthest it can rest.
      expect(await picture(page)).not.toBe(still);
      if (pull === 0) await page.screenshot({ path: info.outputPath('held.png') });
      await page.mouse.up();
      await picture(page);
      ends.push((await places())[0]!);
    }
    await page.screenshot({ path: info.outputPath('pulled.png') });
    const end = ends[3]!;
    const pulled = (await places()).slice(1, EACH);
    info.annotations.push({ type: 'places', description: JSON.stringify({ start, ends, pulled }) });
    expect(Math.hypot(end.x - start.x, end.y - start.y)).toBeGreaterThan(60);
    expect(Math.hypot(end.x - ends[0]!.x, end.y - ends[0]!.y)).toBeLessThan(45);
    expect(pulled.some((place) => place?.pinned)).toBe(true);

    // One undo takes back a whole drag.
    const before = await places();
    await drag(page, hand(end), [x - 40, y]);
    await expect.poll(async () => (await places())[0]).not.toMatchObject({ x: end.x, y: end.y });
    await page.getByRole('application', { name: '记忆画布' }).press('Control+z');
    await expect(page.getByText('已撤销移动')).toBeVisible();
    const where = (all: (Saved | undefined)[]) =>
      all.map((place) => (place?.pinned ? [place.x, place.y] : undefined));
    expect(where(await places())).toEqual(where(before));

    await picture(page);
    await page.mouse.click(...hand(end), { button: 'right' });
    await expect(page.getByRole('menu')).toHaveAttribute('aria-label', '灯塔记录甲');
    await page.getByRole('menuitem', { name: /^固定位置/u }).click();
    await expect(page.getByRole('button', { name: '固定位置' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect((await places())[0]).toMatchObject({ x: end.x, y: end.y, fixed: true });
    await page.getByRole('button', { name: '图例' }).click();
    await picture(page);
    await page.screenshot({ path: info.outputPath('fixed.png') });
    await page.getByRole('button', { name: '放回自动位置' }).click();
    await expect(page.getByText('已放回自动位置')).toBeVisible();
    expect((await places())[0]).toMatchObject({ pinned: false, fixed: false });
    await expect(page.locator('.memory-stage').getByRole('alert')).toHaveCount(0);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

// eslint-disable-next-line no-empty-pattern -- Continuous pointer input with real watcher updates.
test('a held note keeps its placement across a backfill, zoom and a history filter', async ({}, info) => {
  test.setTimeout(180_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-input-'));
  let current;
  try {
    const folder = join(root, 'global-memories');
    await seed(folder);
    const places = await placesIn(root);
    current = await open(root);
    const { page, app } = current;
    const faults: string[] = [];
    page.on('pageerror', (error) => faults.push(error.message));
    page.on('console', (message) => {
      if (message.type() === 'error' || message.type() === 'warning') faults.push(message.text());
    });
    const canvas = await memoryPage(page);
    const { x, y } = await findFirst(page);
    const sample = await readFile(join(folder, 'note-3-5.md'), 'utf8');
    const metrics = async () =>
      app.evaluate(({ app }) =>
        app.getAppMetrics().map((entry) => ({
          type: entry.type,
          cpu: entry.cpu.percentCPUUsage,
          memoryKB: entry.memory.workingSetSize,
          peakKB: entry.memory.peakWorkingSetSize,
        })),
      );
    const before = await metrics();
    const tracing = canvas.evaluate(
      (target) =>
        new Promise<{
          frames: number[];
          feedback: number[];
          inputs: number;
          duration: number;
        }>((resolve) => {
          const frames: number[] = [];
          const feedback: number[] = [];
          let previous: number | undefined;
          let inputs = 0;
          let ended = false;
          const start = performance.now();
          const move = (event: Event) => {
            if (!event.isTrusted) return;
            inputs += 1;
            requestAnimationFrame(() => feedback.push(performance.now() - event.timeStamp));
          };
          target.addEventListener('pointermove', move);
          target.addEventListener(
            'pointerup',
            () => {
              ended = true;
            },
            { once: true },
          );
          const sampleFrame = (t: number) => {
            if (previous !== undefined) frames.push(t - previous);
            previous = t;
            if (ended || performance.now() - start > 30000) {
              target.removeEventListener('pointermove', move);
              resolve({ frames, feedback, inputs, duration: performance.now() - start });
              return;
            }
            requestAnimationFrame(sampleFrame);
          };
          requestAnimationFrame(sampleFrame);
        }),
    );
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 16, y, { steps: 4 });
    for (let batch = 0; batch < 6; batch++) {
      await Promise.all(
        Array.from({ length: 16 }, (_, i) => {
          const n = batch * 16 + i + 100;
          return writeFile(
            join(folder, 'update-' + n + '.md'),
            sample
              .replace(/id: "[^"]+"/u, 'id: "' + note(n) + '"')
              .replace(/\n# [\s\S]*/u, '\n# 补算检查 ' + n + '\n电子观测台读数对照。\n'),
          );
        }),
      );
      await page.mouse.move(x + 20 + 8 * batch, y + 7 * batch, { steps: 12 });
    }
    await page.mouse.up();
    const { frames, feedback, inputs, duration } = await tracing;
    expect(inputs).toBeGreaterThan(10);
    expect(feedback.length).toBeGreaterThan(0);
    const summary = (values: number[]) => {
      const sorted = [...values].sort((a, b) => a - b);
      const rank = (p: number) => sorted[Math.ceil(sorted.length * p) - 1];
      return {
        count: sorted.length,
        p50: rank(0.5),
        p95: rank(0.95),
        p99: rank(0.99),
        max: sorted.at(-1),
        over33: sorted.filter((n) => n > 33.3).length,
      };
    };
    const dragging = await metrics();
    await expect.poll(async () => (await places())[0]?.pin_revision).toBe(1);
    const dropped = (await places())[0]!;
    await expect(page.getByRole('complementary', { name: '记忆详情' })).toContainText('灯塔记录甲');
    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    await search.fill('补算检查');
    await expect(page.getByText('96 条', { exact: true })).toBeVisible({ timeout: 60_000 });
    await page.mouse.move(x, y);
    await page.mouse.wheel(0, 110);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.getByRole('button', { name: '筛选', exact: true }).click();
    const history = page.getByRole('switch', { name: /历史/u });
    await history.click();
    await expect(history).toBeChecked();
    await expect(page.getByText('96 条', { exact: true })).toBeVisible();
    await history.click();
    await expect(page.getByText('96 条', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: '筛选', exact: true }).click();
    await expect(page.getByText('关联还在计算，部分线和圆待更新')).toHaveCount(0, {
      timeout: 60_000,
    });
    expect((await places())[0]).toEqual(dropped);
    await expect(page.locator('.memory-stage').getByRole('alert')).toHaveCount(0);
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    await page.screenshot({ path: info.outputPath('input-after-backfill.png') });
    const environment = await page.evaluate(() => ({
      viewport: [innerWidth, innerHeight],
      scale: devicePixelRatio,
      reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
    }));
    console.log(
      'canvas_input',
      JSON.stringify({
        url: page.url(),
        title: await page.title(),
        environment,
        faults,
        inputs,
        duration,
        frames: summary(frames),
        feedback: summary(feedback),
        before,
        dragging,
        settled: await metrics(),
      }),
    );
    expect(faults).toEqual([]);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
