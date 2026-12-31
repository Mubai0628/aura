import { expect, test, type Page, type TestInfo } from '@playwright/test';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { createHash } from 'node:crypto';
import { selectFixtureNight } from './fixture-night';
import { launch } from './s06/harness';

const repo = resolve(import.meta.dirname, '../../..');
const title = '云雀抄本';
const schemeOf = (page: Page) =>
  page.evaluate(() => getComputedStyle(document.documentElement).colorScheme);

async function seed(root: string) {
  const vault = join(root, 'global-memories');
  await mkdir(vault);
  const sample = await readFile(
    join(repo, 'fixtures/memory/samples/project-a/facts/sunset.md'),
    'utf8',
  );
  const note = sample
    .replace('scope: "project"', 'scope: "global"')
    .replace('status: "archived"', 'status: "active"')
    .replace(/\n# [\s\S]*/u, `\n# ${title}\n用青色封面保存抄本。\n`);
  await writeFile(join(vault, 'lark.md'), note);
}

async function openMemory(page: Page) {
  const nav = page.getByRole('navigation', { name: '设置分类' });
  if (!(await nav.isVisible()))
    await page.getByRole('button', { name: '设置', exact: true }).click();
  await nav.getByRole('button', { name: '记忆', exact: true }).click();
  await expect(page.getByRole('application', { name: '记忆画布' })).toBeVisible();
}

// The element on screen at the gear's middle, and whether the gear has been drawn: the picture
// itself when it lies over the round disc behind it.
const atGearPicture = (page: Page) =>
  page.evaluate(() => {
    const icon = document.querySelector<HTMLCanvasElement>('.memory-gear canvas')!;
    const { data } = icon.getContext('2d')!.getImageData(0, 0, icon.width, icon.height);
    if (!data.some((value) => value > 0)) return 'blank';
    const box = icon.getBoundingClientRect();
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return hit?.getAttribute('class') ?? null;
  });

async function screenshot(page: Page, info: TestInfo, name: string) {
  await page.evaluate(() => document.fonts.ready);
  const dest = info.outputPath(`${name}.png`);
  await page.screenshot({ path: dest });
  await info.attach(name, { path: dest, contentType: 'image/png' });
}

// eslint-disable-next-line no-empty-pattern -- Uses a fresh, isolated Electron/Core process.
test('forget removes the note from the canvas, keyboard undo and drawer restore bring it back', async ({}) => {
  test.setTimeout(100_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-forget-'));
  let current;
  try {
    await seed(root);
    current = await launch(root);
    const { page } = current;
    await openMemory(page);
    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    await search.fill(title);
    const match = page.getByText('1 条', { exact: true });
    const forget = async () => {
      await expect(match).toBeVisible();
      await search.press('Enter');
      await page.getByRole('button', { name: '遗忘这条记忆' }).click();
      await page.getByRole('dialog').getByRole('button', { name: '遗忘', exact: true }).click();
      await expect(page.getByText('没有匹配', { exact: true })).toBeVisible();
    };
    await forget();
    await page.getByRole('application', { name: '记忆画布' }).press('Control+z');
    await forget();
    await page.getByRole('button', { name: '记忆设置', exact: true }).click();
    await page.getByRole('tab', { name: '遗忘记忆' }).click();
    const row = page.getByRole('tabpanel').getByRole('listitem').filter({ hasText: title });
    await row.getByRole('checkbox').check();
    await page.getByRole('button', { name: '恢复选中的遗忘记忆' }).click();
    await expect(row).toHaveCount(0);
    await expect(match).toBeVisible();
    expect(await readFile(join(root, 'global-memories/lark.md'), 'utf8')).toContain(
      '用青色封面保存抄本。',
    );
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

for (const scheme of ['light', 'dark'] as const) {
  // eslint-disable-next-line no-empty-pattern -- Uses the product theme, graph and Vault management.
  test(`damaged day and pins retain notes and report recovery in the ${scheme} theme`, async ({}, info) => {
    test.setTimeout(180_000);
    const root = await mkdtemp(join(tmpdir(), 'aura-memory-canvas-recovery-'));
    let current;
    try {
      await seed(root);
      const bundle = JSON.parse(
        await readFile(join(repo, 'target/aura-dev-runtime/component-manifest.json'), 'utf8'),
      ) as { bundle_namespace: string };
      const control = join(
        root,
        'Local/Aura/namespaces',
        createHash('sha256').update(bundle.bundle_namespace).digest('hex').slice(0, 32),
        'data/memory-association-control',
      );
      const day = join(control, 'weight-day.v1.json');
      await mkdir(control, { recursive: true });
      const damaged = Buffer.from('invalid fixture evaluation date\r\n');
      await writeFile(day, damaged);
      current = await launch(root);
      await current.app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows()[0]!.setSize(1440, 980),
      );
      if (scheme === 'dark') {
        await selectFixtureNight(root, current.app, current.page);
      }
      await expect.poll(() => schemeOf(current!.page)).toBe(scheme);
      await openMemory(current.page);
      const sidebar = current.page.getByRole('complementary', { name: 'Vault 管理' });
      const notice = sidebar.getByRole('alert', { name: '权重评价日' });
      await expect(notice).toHaveCount(1);
      const backup = await notice.locator('code').innerText();
      expect(resolve(dirname(backup))).toBe(resolve(control));
      expect(basename(backup)).toMatch(/^weight-day\.v1\.json\.corrupt-/u);
      expect(await readFile(backup)).toEqual(damaged);
      await screenshot(current.page, info, `weight-day-${scheme}`);
      // The gear shows over its disc at rest, pressed and back at rest.
      const gear = current.page.getByRole('button', { name: '记忆设置', exact: true });
      expect(await atGearPicture(current.page)).toBe('memory-gear-icon');
      await gear.click();
      await expect(gear).toHaveAttribute('aria-expanded', 'true');
      await expect.poll(() => atGearPicture(current!.page)).toBe('memory-gear-icon');
      await gear.click();
      await expect(gear).toHaveAttribute('aria-expanded', 'false');
      await expect.poll(() => atGearPicture(current!.page)).toBe('memory-gear-icon');
      await current.app.close();
      current = undefined;

      const pins = join(dirname(control), 'memory-canvas-pins.v1.json');
      await writeFile(pins, '{');
      current = await launch(root);
      await current.app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows()[0]!.setSize(1440, 980),
      );
      await openMemory(current.page);
      const { page } = current;
      await expect.poll(() => schemeOf(page)).toBe(scheme);
      await expect(page.getByRole('alert', { name: '权重评价日' })).toHaveCount(0);
      const pinNotice = page.getByRole('status').filter({ hasText: '无法读取已保存的位置' });
      await expect(pinNotice).toBeVisible();
      await page.getByRole('searchbox', { name: '搜索记忆' }).fill(title);
      await expect(page.getByText('1 条', { exact: true })).toBeVisible();
      expect(await readFile(pins, 'utf8')).toBe('{');
      await screenshot(page, info, `canvas-pins-${scheme}`);
      await writeFile(pins, '{}');
      await expect(pinNotice).toHaveCount(0, { timeout: 15_000 });
      await expect(page.getByText('1 条', { exact: true })).toBeVisible();
    } finally {
      await current?.app.close();
      await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    }
  });
}

// eslint-disable-next-line no-empty-pattern -- Isolated workspace with real archive and restore.
test('the project view withdraws archived notes and reflects deletion on restore', async ({}, info) => {
  test.setTimeout(150_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-revoke-'));
  let current;
  try {
    await seed(root);
    const workspace = join(root, 'project');
    const project = '蓝鹭观测项目';
    const folder = join(workspace, '.memories');
    await mkdir(folder, { recursive: true });
    const sample = await readFile(
      join(repo, 'fixtures/memory/samples/project-a/facts/sunset.md'),
      'utf8',
    );
    const original = sample
      .replace('status: "archived"', 'status: "active"')
      .replace(/\n# [\s\S]*/u, '\n# 岩岸笔记\n只在项目中使用这个标题。\n');
    await writeFile(join(folder, 'coast.md'), original);
    current = await launch(root);
    const { page, app } = current;
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.setSize(1360, 910));
    const created = await page.evaluate(
      async ({ selected_root, display_name }) => {
        const result = await window.aura.v1.createWorkspace({ selected_root, display_name });
        if (!result.ok) throw new Error(result.error.message);
        return result.value.workspace;
      },
      { selected_root: workspace, display_name: project },
    );
    await openMemory(page);
    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    const enter = async () => {
      await search.fill(project);
      await expect(page.getByText('1 条', { exact: true })).toBeVisible({ timeout: 30_000 });
      await search.press('Enter');
      await page.getByRole('button', { name: '进入项目记忆' }).click();
      await expect(page.getByRole('application', { name: '项目记忆画布' })).toBeVisible();
    };
    await enter();
    await search.fill('岩岸笔记');
    await expect(page.getByText('1 条', { exact: true })).toBeVisible({ timeout: 30_000 });
    await search.press('Enter');
    const details = page.getByRole('complementary', { name: '记忆详情' });
    await expect(details).toContainText('岩岸笔记');
    // Opening the project can change its revision. Match the archive menu and read the
    // current projection immediately before the revision-bound operation.
    const archived = await page.evaluate(async (workspace_id) => {
      const api = window.aura.v1;
      const latest = await api.getWorkspaceSessions();
      if (!latest.ok) throw new Error(latest.error.message);
      const workspace = latest.value.payload.workspaces.find(
        (entry) => entry.workspace_id === workspace_id,
      );
      if (!workspace) throw new Error('Workspace missing before archive');
      return api.archiveWorkspace({
        workspace_id,
        expected_workspace_revision: workspace.revision,
      });
    }, created.workspace_id);
    expect(archived.ok, archived.ok ? undefined : archived.error.message).toBe(true);
    await expect
      .poll(
        async () =>
          page.evaluate(async (id) => {
            const result = await window.aura.v1.getWorkspaceSessions();
            return (
              result.ok &&
              result.value.payload.workspaces.find((entry) => entry.workspace_id === id)?.state
            );
          }, created.workspace_id),
        { timeout: 30_000 },
      )
      .toBe('archived');
    await expect(details).toHaveCount(0);
    await expect(page.getByRole('button', { name: '遗忘这条记忆' })).toHaveCount(0);
    const back = page.getByRole('button', { name: '返回全局记忆' });
    if (await back.isVisible()) await back.click();
    await expect(page.getByRole('application', { name: '记忆画布' })).toBeVisible();
    await search.fill(project);
    await expect(page.getByText('没有匹配', { exact: true })).toBeVisible();
    await screenshot(page, info, 'project-withdrawn');
    await rm(join(folder, 'coast.md'));
    await writeFile(
      join(folder, 'tide.md'),
      original
        .replace(/id: "[^"]+"/u, 'id: "mem_00000000000000000000000113"')
        .replace('岩岸笔记', '潮汐记录'),
    );
    const restored = await page.evaluate(
      async (workspace_id) => window.aura.v1.restoreWorkspace({ workspace_id }),
      created.workspace_id,
    );
    expect(restored.ok).toBe(true);
    await enter();
    await search.fill('潮汐记录');
    await expect(page.getByText('1 条', { exact: true })).toBeVisible({ timeout: 30_000 });
    await search.fill('岩岸笔记');
    await expect(page.getByText('没有匹配', { exact: true })).toBeVisible();
    await screenshot(page, info, 'project-restored');
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
