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

// eslint-disable-next-line no-empty-pattern -- Only the native file picker is substituted.
test('checks a thousand local files progressively, cancels and reopens without losing choices', async ({}, info) => {
  test.setTimeout(180_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-scan-'));
  const origin = join(root, 'source');
  const vault = join(root, 'global-memories');
  const path = (i: number) => join(origin, 'entry-' + String(i).padStart(4, '0') + '.md');
  let current;
  try {
    await mkdir(origin);
    await mkdir(vault);
    const bodies = [
      '# 潮间带\n冬季观测风向。',
      '# 灯塔日志\n夜航只读观测记录。',
      '# 预览后修改\n旧版本。',
      '# 预览后删除\n旧版本。',
      '# 合成凭据\n' + ['ghp_', 'R7z8X3y4'.repeat(5)].join(''),
    ];
    for (let start = 0; start < 1000; start += 40) {
      await Promise.all(
        Array.from({ length: 40 }, (_, i) =>
          writeFile(path(start + i), bodies[start + i] ?? bodies[0]!),
        ),
      );
    }
    current = await launch(root);
    const { app, page } = current;
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    page.on('console', (message) => {
      if (message.type() === 'error' || message.type() === 'warning') errors.push(message.text());
    });
    await app.evaluate(({ dialog, BrowserWindow }, folder) => {
      Reflect.set(dialog, 'showOpenDialog', async () => ({ canceled: false, filePaths: [folder] }));
      BrowserWindow.getAllWindows()[0]!.setSize(1100, 800);
    }, origin);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.getByRole('button', { name: '设置', exact: true }).click();
    await page
      .getByRole('navigation', { name: '设置分类' })
      .getByRole('button', { name: '记忆', exact: true })
      .click();
    const global = page.getByRole('region', { name: '全局记忆', exact: true });
    await global.getByRole('button', { name: '导入', exact: true }).click();
    const panel = page.getByRole('dialog', { name: '导入记忆' });
    const choose = panel.getByRole('button', { name: '选择文件夹' });
    const confirm = panel.getByRole('button', { name: '导入所选笔记' });
    const cancel = panel.getByRole('button', { name: '取消导入' });
    const first = panel.getByRole('checkbox', { name: 'entry-0000.md' });
    await panel.evaluate((host) => {
      const timings: Record<string, number> = {};
      const record = (name: string) => {
        timings[name] ??= performance.now();
      };
      host.addEventListener('click', (event) => {
        if (!(event.target instanceof Element)) return;
        if (event.target.closest('.memory-import-choose-folder')) {
          if (timings.start) record('reopen');
          else record('start');
        }
        if (event.target.closest('.memory-import-cancel')) record('cancel');
      });
      const observer = new MutationObserver(() => {
        const text = host.querySelector('[role=status]')?.textContent ?? '';
        if (text.includes('已取消')) record('cancelled');
        if (text.includes('已检查')) record(timings.reopen ? 'second_manifest' : 'manifest');
        if (timings.reopen && host.querySelector('.memory-import-candidates input:enabled'))
          record('first_row');
        if (text.includes('找到 1000')) {
          record('complete');
          observer.disconnect();
        }
        host.setAttribute('data-import-timing', JSON.stringify(timings));
      });
      observer.observe(host, { childList: true, characterData: true, subtree: true });
    });
    await choose.click();
    await expect(panel.getByText(/已检查 .* \/ 1000/u)).toBeVisible({ timeout: 30_000 });
    await expect(confirm).toBeDisabled();
    await cancel.click();
    await expect(panel.getByText(/已取消/u)).toBeVisible();
    await expect(global.locator('.memory-count')).toHaveText('0');
    await choose.click();
    await expect(first).toBeEnabled({ timeout: 30_000 });
    await first.focus();
    await first.press('Space');
    await expect(first).not.toBeChecked();
    await expect(confirm).toBeEnabled({ timeout: 60_000 });
    await expect(first).not.toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'entry-0004.md' })).not.toBeChecked();
    const list = panel.locator('.memory-import-candidates');
    expect(
      await list.evaluate((element) => element.scrollWidth - element.clientWidth),
    ).toBeLessThanOrEqual(1);
    await page.screenshot({ path: info.outputPath('import-preview-narrow.png') });
    const before = await list.evaluate((element) => {
      element.scrollTop = 280;
      return element.scrollTop;
    });
    await panel.getByRole('button', { name: '加载更多候选' }).click();
    await expect(panel.getByRole('checkbox', { name: 'entry-0048.md' })).not.toBeChecked();
    expect(await list.evaluate((element) => element.scrollTop)).toBe(before);
    await writeFile(path(2), '# 预览后修改\n新版本。');
    await rm(path(3));
    await confirm.click();
    await expect(panel.getByRole('status')).toHaveText('已导入 1 / 3');
    await expect(panel.getByText('来源已变化，请重新预览。')).toHaveCount(2);
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    await page.screenshot({ path: info.outputPath('import-skipped.png') });
    const timings = JSON.parse((await panel.getAttribute('data-import-timing'))!) as Record<
      string,
      number
    >;
    console.log(
      'import_ui',
      JSON.stringify({
        url: page.url(),
        title: await page.title(),
        errors,
        viewport: await page.evaluate(() => [innerWidth, innerHeight, devicePixelRatio]),
        manifest_ms: timings.manifest! - timings.start!,
        first_ms: timings.first_row! - timings.reopen!,
        complete_ms: timings.complete! - timings.reopen!,
        cancel_ms: timings.cancelled! - timings.cancel!,
      }),
    );
    expect(errors).toEqual([]);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
