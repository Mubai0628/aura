import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { expect, test } from '@playwright/test';
import { launch } from './s06/harness';

const sha = (data: Buffer) => createHash('sha256').update(data).digest('hex');

// eslint-disable-next-line no-empty-pattern -- The chooser is the only substituted surface.
test('imports one approved note through the desktop and lists the receipt on its timeline', async ({}) => {
  test.setTimeout(120_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-import-'));
  let current;
  try {
    const vault = join(root, 'global-memories');
    const origin = join(root, 'sources');
    await mkdir(vault);
    await mkdir(origin);
    const existing = '# 记录夹目录\n备忘文件放进木架的侧格。\n';
    const base = await readFile(
      resolve(import.meta.dirname, '../../../fixtures/memory/samples/project-a/facts/sunset.md'),
      'utf8',
    );
    await writeFile(
      join(vault, 'known.md'),
      base
        .replace('scope: "project"', 'scope: "global"')
        .replace('status: "archived"', 'status: "active"')
        .replace(/\n# [\s\S]*/u, '\n' + existing),
    );
    const sourceNames = ['same.md', 'private.md', 'ledger.txt'];
    for (const [i, body] of [
      existing,
      '# 凭据示例\n' + ['ghp_', 'R7z8X3y4'.repeat(5)].join('') + '\n',
      '# 银珠手账\n小石桥旁记录潮位。\n',
    ].entries()) {
      await writeFile(join(origin, sourceNames[i]!), body);
    }
    const sourceHashes = () =>
      Promise.all(sourceNames.map(async (name) => sha(await readFile(join(origin, name)))));
    const before = await sourceHashes();
    current = await launch(root);
    const { app, page } = current;
    await app.evaluate(({ dialog }, folder) => {
      Reflect.set(dialog, 'showOpenDialog', async () => ({ canceled: false, filePaths: [folder] }));
    }, origin);
    await page.getByRole('button', { name: '设置', exact: true }).click();
    await page
      .getByRole('navigation', { name: '设置分类' })
      .getByRole('button', {
        name: '记忆',
        exact: true,
      })
      .click();
    const global = page.getByRole('region', { name: '全局记忆', exact: true });
    await global.getByRole('button', { name: '导入', exact: true }).click();
    const panel = page.getByRole('dialog', { name: '导入记忆', exact: true });
    await panel.getByRole('button', { name: '选择文件夹' }).click();
    await expect(panel.getByText('正文相同', { exact: true })).toBeVisible();
    await expect(panel.getByText('疑似含有凭据', { exact: true })).toBeVisible();
    await expect(panel.getByRole('checkbox', { name: 'same.md' })).not.toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'private.md' })).not.toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'ledger.txt' })).toBeChecked();
    await panel.getByRole('button', { name: '导入所选笔记' }).click();
    await expect(panel.getByRole('status')).toHaveText('已导入 1 / 1');
    await panel.getByRole('button', { name: '关闭', exact: true }).click();
    await expect(global.locator('.memory-count')).toHaveText('2');
    await global.getByRole('button', { name: '更多', exact: true }).click();
    await page.getByRole('menuitem', { name: '最近修改与时间线' }).click();
    const timeline = page.getByRole('dialog', { name: '最近修改与时间线' });
    const entry = timeline
      .getByRole('listitem')
      .filter({ hasText: /银珠手账.*导入.*ledger\.txt.*任务 art_/u });
    await expect(entry).toBeVisible();
    await timeline.getByRole('button', { name: '关闭', exact: true }).click();
    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    await search.fill('银珠手账');
    await expect(page.getByText('1 条', { exact: true })).toBeVisible();
    await search.press('Enter');
    await expect(page.getByRole('button', { name: '遗忘这条记忆' })).toBeVisible();
    expect(await sourceHashes()).toEqual(before);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
