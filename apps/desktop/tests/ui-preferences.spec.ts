import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { launch } from './s06/harness';

const repo = resolve(import.meta.dirname, '../../..');

/** Notes without a first-level heading, which the canvas names after their own text. */
async function seed(folder: string) {
  await mkdir(folder);
  const sample = await readFile(
    join(repo, 'fixtures/memory/samples/project-a/facts/sunset.md'),
    'utf8',
  );
  const bodies = [
    '- **照明**使用[灯带](https://fixture.invalid)。第二句。',
    '## 灯罩规格\n\n正文。',
  ];
  for (const [n, body] of bodies.entries())
    await writeFile(
      join(folder, `plain-${n}.md`),
      sample
        .replace(/id: "[^"]+"/u, `id: "mem_${String(n + 1).padStart(26, '0')}"`)
        .replace('scope: "project"', 'scope: "global"')
        .replace('status: "archived"', 'status: "active"')
        .replace(/\n# [\s\S]*/u, `\n${body}\n`),
    );
}

/** What Main keeps for the next start, before Core can be asked. */
async function mirror(root: string) {
  const name = 'ui-gpu-preference.v1.json';
  const found = (await readdir(root, { recursive: true })).filter((path) => path.endsWith(name));
  expect(found).toHaveLength(1);
  return JSON.parse(await readFile(join(root, found[0]!), 'utf8')) as unknown;
}

const section = async (page: Page, name: string) => {
  const nav = page.getByRole('navigation', { name: '设置分类' });
  if (!(await nav.isVisible()))
    await page.getByRole('button', { name: '设置', exact: true }).click();
  await nav.getByRole('button', { name, exact: true }).click();
};

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core rather than a browser fixture.
test('高帧模式 and 载入动画 hold across a restart, and the canvas finds a note by the title it shows', async ({}) => {
  test.setTimeout(150_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-ui-preferences-'));
  let current: Awaited<ReturnType<typeof launch>> | undefined;
  const forced = () =>
    current!.app.evaluate(({ app }) => app.commandLine.hasSwitch('force_high_performance_gpu'));
  try {
    await seed(join(root, 'global-memories'));
    current = await launch(root);
    let { page } = current;
    expect(await forced()).toBe(true);
    await expect.poll(() => mirror(root)).toEqual({ schema_version: 1, high_frame_rate: true });
    await section(page, '通用');
    const frames = () => page.getByRole('switch', { name: '高帧模式' });
    await expect(frames()).toBeChecked();
    await frames().click();
    await expect(frames()).not.toBeChecked();
    await expect.poll(() => mirror(root)).toEqual({ schema_version: 1, high_frame_rate: false });

    await section(page, '记忆');
    const memories = () => page.locator('.memory-stage[data-lively]');
    await expect(memories()).toHaveCount(1);
    await page.getByRole('button', { name: '记忆设置' }).click();
    const entrance = () => page.getByRole('switch', { name: '载入动画' });
    await expect(entrance()).toBeChecked();
    await entrance().click();
    await expect(entrance()).not.toBeChecked();
    await expect(memories()).toHaveCount(0);

    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    for (const title of ['照明使用灯带', '灯罩规格']) {
      await search.fill(title);
      await expect(page.getByText('1 条', { exact: true })).toBeVisible();
      await search.press('Enter');
      await expect(page.getByRole('complementary', { name: '记忆详情' })).toContainText(title);
    }

    await current.app.close();
    current = await launch(root);
    page = current.page;
    expect(await forced()).toBe(false);
    await section(page, '通用');
    await expect(frames()).not.toBeChecked();
    await section(page, '记忆');
    await page.getByRole('button', { name: '记忆设置' }).click();
    await expect(entrance()).not.toBeChecked();
    await expect(memories()).toHaveCount(0);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
});
