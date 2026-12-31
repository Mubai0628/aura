import { expect, test, type Locator, type Page } from '@playwright/test';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { contrast } from './color-contrast';
import { prepare, fixtureIndex, overview } from './checkpoint-fixture';
import { settingsPage } from './settings-page';
import { selectFixtureNight } from './fixture-night';
import { writeProvider } from './s06-file-write-provider.mjs';
import { launch, history, hash, submit, changeMode } from './s06/harness';
import { armReadOnlyWrite } from './s06/setup';

async function timings(page: Page) {
  const measures = await page.evaluate(async () => {
    const duration: number[] = [];
    const deltas: number[] = [];
    let done = false;
    const frames = new Promise<void>((resolve) => {
      let last = 0;
      function sample(t: number) {
        if (last) deltas.push(t - last);
        last = t;
        if (done && deltas.length >= 12) resolve();
        else requestAnimationFrame(sample);
      }
      requestAnimationFrame(sample);
    });
    for (let i = 0; i < 12; i++) {
      const start = performance.now();
      const result = await window.aura.v1.storage!.checkpoints({
        view: { scope: 'projects' },
        offset: 0,
      });
      if (!result.ok) throw Error(result.error.code);
      duration.push(performance.now() - start);
    }
    done = true;
    await frames;
    return {
      firstMs: duration.shift(),
      warmMs: duration.sort((a, b) => a - b),
      frames: deltas.length,
      slowFrames: deltas.filter((n) => n > 50).length,
      frameMax: Math.max(...deltas),
    };
  });
  console.log('checkpoint_latency', JSON.stringify(measures));
}

async function visual(panel: Locator, night: boolean) {
  const stats = await panel.evaluate(async (node) => {
    const face = node.querySelector('.checkpoint-list [aria-pressed=true] .stone-face')!;
    const row = node.querySelector('.checkpoint-record')!;
    const list = node.querySelector('.checkpoint-list')!;
    const animation = getComputedStyle(list).animationDuration;
    await Promise.allSettled(
      node
        .getAnimations({ subtree: true })
        .filter((a) => a.effect?.getTiming().iterations !== Infinity)
        .map((a) => a.finished),
    );
    return {
      ink: getComputedStyle(face).color,
      bg: getComputedStyle(face).backgroundColor,
      label: getComputedStyle(row).color,
      surface: getComputedStyle(node).backgroundColor,
      animation,
    };
  });
  const iconContrast = contrast(stats.ink, stats.bg);
  const labelContrast = contrast(stats.label, stats.surface);
  console.log(
    'checkpoint_visual',
    JSON.stringify({ night, ...stats, iconContrast, labelContrast }),
  );
  expect.soft(iconContrast).toBeGreaterThanOrEqual(3);
  expect.soft(labelContrast).toBeGreaterThanOrEqual(4.5);
  if (night) expect.soft(parseFloat(stats.animation)).toBeLessThan(0.001);
  else expect.soft(parseFloat(stats.animation)).toBeGreaterThan(0);
}

async function done(page: Page, session: string) {
  await expect
    .poll(
      async () => {
        const r = await history(page, session);
        return !r.active && r.turns.at(-1)?.turn.state.state;
      },
      { timeout: 30000, intervals: [80, 150, 220] },
    )
    .toBe('completed');
  return (await history(page, session)).turns.at(-1)!.turn.turn_task_id;
}

function example(n: number) {
  const header = 'export const revision = ' + String(n).padStart(3, '0') + ';\n';
  let result = header;
  let i = 0;
  while (result.length + 96 < 100 * 1024) {
    result +=
      'export const field' +
      i +
      ' = { label: "Value ' +
      i +
      '", id: ' +
      (i * 17 + 1) +
      ', visible: ' +
      (i % 7 !== 0) +
      ' };\n';
    i++;
  }
  return result + '//' + ' '.repeat(100 * 1024 - result.length - 3) + '\n';
}

// eslint-disable-next-line no-empty-pattern -- real application, workspace, DPAPI and IPC; scripted local model.
test('checkpoint storage survives restart, discloses costs and protects a pinned shared version during cleanup', async ({}, info) => {
  test.setTimeout(300000);
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-storage-'));
  const workspace = join(root, 'repo');
  let host: Awaited<ReturnType<typeof launch>> | undefined;
  let provider: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    const { profile, git } = await prepare(root, workspace);
    const path = 'example-100.ts';
    const file = join(workspace, path);
    await writeFile(file, example(0));
    await git(['add', '--', path]);
    const index = (await git(['ls-files', '--stage'])).stdout;
    let plan: { tool: string; arguments: Record<string, unknown> } | undefined;
    provider = await writeProvider({
      path,
      text: '',
      planAction: (r) => (r.step === 0 && plan ? plan : { tool: null, arguments: {} }),
    });
    const start = async () => launch(root, { AURA_GIT_TEST_PROFILE: profile });
    host = await start();
    const capture = async (name: string) => {
      const data = await host!.app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(data));
    };
    const { page } = host;
    const faults: string[] = [];
    page.on('pageerror', (e) => faults.push(e.name));
    await host.app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(1220, 832),
    );
    const setup = await armReadOnlyWrite(page, workspace, provider.url, {
      title: '测试项目',
      text: '预览项目代码。',
    });
    const session = setup.sessionId as string;
    expect(setup.error).toBeUndefined();
    await page.locator('.session-row').first().click();
    await done(page, session);
    await changeMode(page, session, 'workspace_read_write');
    const initial = await overview(page);
    expect(initial.policy).toEqual({
      retention_days: 30,
      recent_tasks: 100,
      soft_limit_mib: 1024,
      hard_limit_mib: 2048,
    });
    expect(initial.used_bytes).toBe(0);
    const turns: string[] = [];
    for (let i = 1; i <= 10; i++) {
      const expected_hash = await hash(page, setup.workspaceId as string, session, path);
      plan = {
        tool: 'fs.patch',
        arguments: {
          path,
          expected_hash,
          unified_diff:
            '--- a/' +
            path +
            '\n+++ b/' +
            path +
            '\n@@ -1 +1 @@\n-' +
            example(i - 1).split('\n')[0] +
            '\n+' +
            example(i).split('\n')[0] +
            '\n',
        },
      };
      await submit(page, session, '更新版本到 ' + i + '。');
      turns.push(await done(page, session));
      expect((await readFile(file, 'utf8')) === example(i)).toBe(true);
    }
    await timings(page);
    const first = await overview(page);
    expect(first.usage.tasks).toBe(10);
    expect(first.usage.protected).toBe(0);
    expect(first.charged_bytes).toBe(first.used_bytes);
    expect(first.used_bytes).toBeLessThan(1024 * 1024);
    const db = await fixtureIndex(root);
    try {
      const data = db
        .prepare(
          'SELECT count(*) AS bodies,count(basis) AS deltas,sum(length(envelope)) AS compressed FROM objects',
        )
        .get();
      expect(data?.bodies).toBe(11);
      expect(data?.deltas).toBeGreaterThan(0);
      console.log(
        'real_checkpoints',
        JSON.stringify({ changes: 10, bytes: first.used_bytes, usage: first.usage, ...data }),
      );
    } finally {
      db.close();
    }
    const tab = await settingsPage(page, '存储');
    const area = tab.getByRole('region', { name: '文件检查点' });
    await area.getByRole('button', { name: /按项目查看/ }).click();
    await area.getByRole('button', { name: /测试项目/ }).click();
    const sessionRow = area.locator('.checkpoint-record').first();
    await sessionRow.click();
    const pins = area.getByRole('button', { name: '固定检查点', exact: true });
    await expect(pins).toHaveCount(10);
    await area.scrollIntoViewIfNeeded();
    const rowTop = () =>
      area.evaluate(async (node) => {
        await Promise.allSettled(
          node
            .getAnimations({ subtree: true })
            .filter((a) => a.effect?.getTiming().iterations !== Infinity)
            .map((a) => a.finished),
        );
        return (
          node.querySelector('.checkpoint-list li')!.getBoundingClientRect().top -
          node.getBoundingClientRect().top
        );
      });
    const topBeforePin = await rowTop();
    await capture('tasks');
    await pins.first().focus();
    await pins.first().press('Enter');
    await expect(area.getByRole('button', { name: '取消固定' })).toHaveCount(1);
    await page.mouse.move(0, 0);
    await visual(area, false);
    const movement = Math.abs((await rowTop()) - topBeforePin);
    console.log('pin_row_movement', movement);
    expect(movement).toBeLessThanOrEqual(1);
    const stale = await page.evaluate(async (expected_revision) => {
      const r = await window.aura.v1.storage!.updateCheckpoints({
        expected_revision,
        change: { action: 'clean' },
      });
      return r.ok;
    }, first.revision);
    expect(stale).toBe(false);
    await area.getByRole('button', { name: '保留策略' }).click();
    const dialog = page.getByRole('dialog', { name: '保留策略' });
    const days = dialog.getByRole('spinbutton', { name: '普通记录保留天数' });
    await days.fill('7');
    await expect(dialog.getByText(/按新策略可清理/)).toBeVisible();
    expect((await overview(page)).policy.retention_days).toBe(30);
    await capture('policy');
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: '舍弃', exact: true }).click();
    await expect(dialog).toHaveCount(0);
    expect((await overview(page)).policy.retention_days).toBe(30);
    await area.getByRole('button', { name: '保留策略' }).click();
    // Another client saves while this copy of the editor is still open.
    const other = await page.evaluate(
      async (policy) => {
        const api = window.aura.v1.storage!;
        const preview = await api.checkpoints({
          view: { scope: 'projects' },
          offset: 0,
          simulate: policy,
        });
        if (!preview.ok) throw Error(preview.error.code);
        return (
          await api.updateCheckpoints({
            expected_revision: preview.value.revision,
            change: { action: 'configure', policy },
          })
        ).ok;
      },
      { ...initial.policy, retention_days: 14 },
    );
    expect(other).toBe(true);
    await days.fill('7');
    const loadLatest = dialog.getByRole('button', { name: '载入最新值' });
    await expect(loadLatest).toBeVisible();
    await expect(dialog.getByRole('button', { name: '保存策略' })).toBeDisabled();
    await loadLatest.press('Enter');
    await expect(days).toBeFocused();
    await expect(days).toHaveValue('14');
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    expect((await overview(page)).policy.retention_days).toBe(14);
    await area.getByRole('button', { name: '保留策略' }).click();
    await days.fill('7');
    await dialog.getByRole('button', { name: '保存策略' }).click();
    await expect(dialog).toHaveCount(0);
    expect((await overview(page)).policy.retention_days).toBe(7);
    await selectFixtureNight(root, host.app, page);
    await host.app.close();
    host = undefined;
    const old = await fixtureIndex(root);
    try {
      // Simulate the clock in this isolated database. Never alter the machine clock.
      expect(
        old.prepare('UPDATE receipts SET created=created-? WHERE session=?').run(8 * 86400, session)
          .changes,
      ).toBe(10);
    } finally {
      old.close();
    }
    host = await start();
    const page2 = host.page;
    page2.on('pageerror', (e) => faults.push(e.name));
    await page2.emulateMedia({ reducedMotion: 'reduce' });
    await host.app.evaluate(({ BrowserWindow }) => {
      const w = BrowserWindow.getAllWindows()[0]!;
      w.setContentSize(870, 590);
      w.webContents.setZoomFactor(1.25);
    });
    const reopened = await overview(page2);
    expect(reopened.policy.retention_days).toBe(7);
    expect(reopened.usage.pinned).toBe(1);
    expect(reopened.usage.reclaimable_tasks).toBe(9);
    const again = await settingsPage(page2, '存储');
    const panel = again.getByRole('region', { name: '文件检查点' });
    const clean = panel.getByRole('button', { name: '清理可释放项' });
    await clean.click();
    const confirm = page2.getByRole('dialog');
    await expect(confirm).toContainText('9 个任务');
    await capture('confirm');
    await page2.keyboard.press('Escape');
    await expect(confirm).toHaveCount(0);
    expect((await overview(page2)).usage.tasks).toBe(10);
    await clean.click();
    await confirm.getByRole('button', { name: '清理', exact: true }).click();
    await expect.poll(async () => (await overview(page2)).usage.tasks).toBe(1);
    await panel.getByRole('button', { name: '已固定的检查点' }).click();
    await expect(panel.getByRole('button', { name: '取消固定' })).toBeVisible();
    await panel.scrollIntoViewIfNeeded();
    const snapshot = await panel.evaluate((node) => {
      const box = node.getBoundingClientRect();
      return {
        size: [innerWidth, innerHeight],
        scale: devicePixelRatio,
        width: box.width,
        overflow: node.scrollWidth - node.clientWidth,
        actions: Array.from(node.querySelectorAll('button'))
          .filter((b) => b.offsetWidth > 0)
          .every((b) => {
            const rect = b.getBoundingClientRect();
            return rect.left >= box.left - 1 && rect.right <= box.right + 1;
          }),
        reduced: matchMedia('(prefers-reduced-motion: reduce)').matches,
      };
    });
    console.log('compact_storage', JSON.stringify(snapshot));
    expect(snapshot.actions).toBe(true);
    expect(snapshot.overflow).toBeLessThanOrEqual(1);
    await visual(panel, true);
    await capture('pinned-night');
    await panel.locator('.checkpoint-record').first().click();
    await expect(page2.getByRole('dialog', { name: '执行记录' })).toContainText(path);
    await page2.keyboard.press('Escape');
    await panel.getByRole('button', { name: '取消固定' }).click();
    await expect.poll(async () => (await overview(page2)).usage.pinned).toBe(0);
    const projection = await history(page2, session);
    expect(turns.every((id) => projection.turns.some((row) => row.turn.turn_task_id === id))).toBe(
      true,
    );
    expect((await git(['ls-files', '--stage'])).stdout).toBe(index);
    expect((await readFile(file, 'utf8')) === example(10)).toBe(true);
    if (process.env.AURA_CHECKPOINT_MEASURE_IDLE === '1') {
      await host.app.close();
      host = undefined;
      const tick = Date.now();
      host = await start();
      const fresh = host.page;
      const before = await overview(fresh);
      expect(before.usage).toMatchObject({ tasks: 1, pinned: 0, reclaimable_tasks: 1 });
      await expect
        .poll(async () => (await overview(fresh)).usage.tasks, {
          timeout: 120_000,
          intervals: [3000, 5000],
        })
        .toBe(0);
      const after = await overview(fresh);
      expect((await history(fresh, session)).turns).toHaveLength(projection.turns.length);
      expect((await readFile(file, 'utf8')) === example(10)).toBe(true);
      console.log(
        'idle_storage',
        JSON.stringify({
          wallMs: Date.now() - tick,
          from: before.used_bytes,
          to: after.used_bytes,
          tasks: after.usage.tasks,
          history: projection.turns.length,
        }),
      );
    }
    expect(faults).toEqual([]);
    expect(provider.errors).toEqual([]);
  } finally {
    await host?.app.close();
    await provider?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
  }
});
