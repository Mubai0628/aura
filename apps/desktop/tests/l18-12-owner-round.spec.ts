import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { armOwnerRound } from './l18-11/arm';
import { addSecondProvider, thumbTravel } from './l18-12/arm';
import { pixelAudit, type PixelFinding } from './pixel/audit';
import { launch } from './s06/harness';
import { settingsPage } from './settings-page';

// In the real window with the real Core; no model is asked anything.

/** The pixel audit, given the page a few moments to settle. */
async function settled(page: Page) {
  let findings: PixelFinding[] = await pixelAudit(page);
  for (let tries = 0; findings.length > 0 && tries < 10; tries += 1) {
    await page.waitForTimeout(500);
    findings = await pixelAudit(page);
  }
  return findings;
}

// eslint-disable-next-line no-empty-pattern -- real Electron/Core in TEMP; no model is asked anything.
test('L18.12 the sidebar foot, the model page, each provider’s filter, its switch and where turns operate programs', async ({}, info) => {
  test.setTimeout(240_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-l18-12-owner-'));
  await info.attach('isolated-data-root', { body: root, contentType: 'text/plain' });
  const workspace = join(root, 'workspace');
  await mkdir(workspace, { recursive: true });
  const { app, page } = await launch(root);
  try {
    const armed = await armOwnerRound(page, workspace);
    expect(armed).not.toHaveProperty('error');
    expect(await addSecondProvider(page)).toEqual({ ok: true });
    await expect(page.locator('.app-shell[data-core-state="ready"]')).toBeVisible({
      timeout: 60_000,
    });

    // The sidebar's foot holds 设置 and nothing else.
    await page.locator('.session-row').first().click();
    const foot = page.locator('.sidebar-footer');
    await expect(foot.locator(':scope > *')).toHaveCount(1);
    await expect(foot).toHaveText('设置');
    for (const gone of ['Aura Core 已就绪', '本地运行 · 无需登录'])
      await expect(page.getByText(gone)).toHaveCount(0);

    // No 侧边对话: neither in the tool menu nor behind Ctrl+Alt+S.
    await page.getByRole('button', { name: '打开工具' }).click();
    const tools = page.getByRole('menu', { name: '选择工具' }).getByRole('menuitem');
    await expect(tools.first()).toBeVisible();
    expect(await tools.allTextContents()).not.toContainEqual(expect.stringContaining('侧边对话'));
    await page.keyboard.press('Escape');
    await page.keyboard.press('Control+Alt+S');
    await expect(page.getByText(/侧边对话/u)).toHaveCount(0);

    // 设置 → 模型: refreshing the catalog is the title row's own button, at its end; the catalog has
    // no label or status line of its own.
    const shown = await settingsPage(page, '模型');
    const titleRow = shown.locator('.page-title');
    const refresh = titleRow.getByRole('button', { name: '刷新 models.dev 目录' });
    await expect(refresh).toBeVisible();
    const placed = await titleRow.evaluate((row) => {
      const title = row.querySelector('h2')!.getBoundingClientRect();
      const button = [...row.querySelectorAll('button')].at(-1)!.getBoundingClientRect();
      const box = row.getBoundingClientRect();
      const padding = parseFloat(getComputedStyle(row).paddingRight);
      return {
        atEnd: Math.abs(box.right - padding - button.right) <= 1,
        level: Math.abs(title.top + title.height / 2 - (button.top + button.height / 2)) <= 4,
      };
    });
    expect(placed).toEqual({ atEnd: true, level: true });
    await expect(page.getByRole('button', { name: '刷新 models.dev 目录' })).toHaveCount(1);
    await expect(page.getByRole('heading', { name: 'Provider', exact: true })).toHaveCount(0);
    await expect(page.getByText(/models\.dev 目录 ·/u)).toHaveCount(0);
    await titleRow.screenshot({ path: info.outputPath('model-title-row.png') });

    // 只看已配置 is each provider's own: on for the first provider, still off for the second, and
    // on again for the first when the user comes back to it.
    const models = page.getByRole('region', { name: /的模型$/u });
    const titles = models.locator('.item strong');
    const onlyReady = models.getByRole('button', { name: '只看已配置' });
    await expect(titles).toHaveText(['就绪模型', '草稿模型']);
    await onlyReady.click();
    await expect(titles).toHaveText(['就绪模型']);
    await page.getByRole('button', { name: 'L18.12 乙', exact: true }).click();
    await expect(titles).toHaveText(['乙就绪', '乙草稿']);
    await expect(onlyReady).toHaveAttribute('aria-pressed', 'false');
    await onlyReady.click();
    await expect(titles).toHaveText(['乙就绪']);
    await onlyReady.click();
    await expect(titles).toHaveText(['乙就绪', '乙草稿']);
    await page.getByRole('button', { name: 'L18.11 服务', exact: true }).click();
    await expect(onlyReady).toHaveAttribute('aria-pressed', 'true');
    await expect(titles).toHaveText(['就绪模型']);
    // A switch's thumb glides there in many frames rather than jumping in two.
    const proxy = page.getByRole('switch', { name: '启用网络代理' });
    await proxy.scrollIntoViewIfNeeded();
    await proxy.hover();
    const reduced = await page.evaluate(
      () => matchMedia('(prefers-reduced-motion: reduce)').matches,
    );
    const travel = await thumbTravel(page, '[aria-label="启用网络代理"] .aura-switch-thumb', () =>
      proxy.click(),
    );
    await info.attach('switch-travel', { body: JSON.stringify(travel), contentType: 'text/plain' });
    // How large a switch is follows the window; its thumb crosses what its height leaves free.
    const way = await proxy.evaluate((box) => box.clientWidth - box.clientHeight);
    const between = new Set(
      travel.filter((x) => x > 0.5 && x < way - 0.5).map((x) => x.toFixed(1)),
    );
    if (reduced) expect(between.size).toBe(0);
    else expect(between.size).toBeGreaterThanOrEqual(3);
    expect(travel.at(-1)).toBe(way);
    await proxy.click();
    await page.mouse.move(0, 0);
    expect(await settled(page)).toEqual([]);

    // 设置 → 高级功能: where new turns operate programs, and the keys that take over in either.
    await page
      .locator('.settings-navigation')
      .getByRole('button', { name: '高级功能', exact: true })
      .click();
    await page.getByRole('switch', { name: '电脑操控' }).click();
    const mode = page.getByRole('radiogroup', { name: '操控方式' });
    await expect(mode.getByRole('radio', { name: '前台' })).toBeChecked();
    expect(await mode.getByRole('radio').allTextContents()).toEqual(['前台', '小窗']);
    await mode.getByRole('radio', { name: '小窗' }).click();
    await expect
      .poll(() =>
        page.evaluate(async () => {
          const read = await window.aura.v1.computer?.settings();
          return read?.ok ? [read.value.settings.enabled, read.value.settings.mode] : read;
        }),
      )
      .toEqual([true, 'child_session']);
    await expect(page.getByRole('textbox', { name: '停止快捷键' })).toHaveValue('Ctrl+Alt+Q');
    await expect(page.getByRole('textbox', { name: '小窗停止快捷键', exact: true })).toHaveCount(0);
    await page.locator('.settings-page').screenshot({ path: info.outputPath('computer.png') });
    expect(await settled(page)).toEqual([]);

    // The composer offers no desktop of its own while computer control is on.
    await page.getByRole('button', { name: '返回会话' }).click();
    await expect(page.getByRole('textbox', { name: '输入消息' })).toBeVisible();
    await page.waitForTimeout(5_500);
    await expect(page.getByRole('button', { name: /^电脑：/u })).toHaveCount(0);
    expect(await settled(page)).toEqual([]);
  } finally {
    await app.close();
  }
});
