import { expect, test, type TestInfo } from '@playwright/test';
import { prepare, fixtureIndex, interruptFixtureCommand, overview } from './checkpoint-fixture';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { writeProvider } from './s06-file-write-provider.mjs';
import { absent, changeMode, history, launch, submit } from './s06/harness';
import { armReadOnlyWrite } from './s06/setup';
import { contrast } from './color-contrast';
import { selectFixtureNight } from './fixture-night';

// eslint-disable-next-line no-empty-pattern -- The provider is scripted. Git, Core, tools, and IPC are real.
test('stopping after a file write lets the user review and undo only that file before resuming', async ({}, info) => {
  await exercise(info, 'resume');
});

// eslint-disable-next-line no-empty-pattern -- Use the same real application on a shorter window.
test('compact review keeps later instructions, the selected change and actions reachable', async ({}, info) => {
  await exercise(info, 'later');
});

// eslint-disable-next-line no-empty-pattern -- Scripted model and one simulated terminal command receipt.
test('an uncertain command leaves the turn paused after restoring only the checked file', async ({}, info) => {
  await exercise(info, 'uncertain');
});

async function exercise(info: TestInfo, scenario: 'resume' | 'later' | 'uncertain') {
  test.setTimeout(180_000);
  const later = scenario === 'later';
  const uncertain = scenario === 'uncertain';
  const lastStep = uncertain ? 2 : 1;
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-turn-review-'));
  const workspace = join(root, 'repo');
  const target = uncertain ? 'solitaire.html' : 'agent-note.txt';
  const extra = 'styles.css';
  const path = join(workspace, target);
  let current;
  let model: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    const { profile, kept, git } = await prepare(root, workspace);
    let armed = false;
    let writer: string | undefined;
    let writes = 0;
    let capacityProbe = false;
    model = await writeProvider({
      path: target,
      text: uncertain
        ? '<!doctype html>\n<html lang="zh-CN">\n<head>\n  <meta charset="utf-8">\n  <title>本地记录</title>\n  <link rel="stylesheet" href="styles.css">\n</head>\n<body>\n  <main>synthetic field journal</main>\n</body>\n</html>\n'
        : 'synthetic field journal\n',
      planAction(request, action) {
        if (armed && !writer && request.step === 0) {
          writer = request.turn;
          writes += 1;
          return action;
        }
        if (uncertain && request.turn === writer) {
          if (request.step === 1)
            return {
              ...action,
              arguments: { ...action.arguments, path: extra, text: 'main { display: grid; }\n' },
            };
        }
        if (!capacityProbe && request.turn === writer && request.step === lastStep)
          model!.delayHeadersNext(9_000);
        return { tool: null, arguments: {} };
      },
    });
    current = await launch(root, { AURA_GIT_TEST_PROFILE: profile });
    const { app, page } = current;
    const capture = async (name: string) => {
      const bytes = await app.evaluate(async ({ BrowserWindow }) => {
        const image = await BrowserWindow.getAllWindows()[0]!.webContents.capturePage();
        return image.toPNG();
      });
      await writeFile(info.outputPath(name), Buffer.from(bytes));
    };
    const faults: string[] = [];
    page.on('pageerror', (error) => faults.push(error.message));
    page.on('console', (message) => {
      if (message.type() === 'error' || message.type() === 'warning') faults.push(message.text());
    });
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.setSize(1220, 820));
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '临时校对任务',
      text: '准备一份本地记录。',
    });
    expect(setup.error).toBeUndefined();
    const session = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await expect
      .poll(async () => (await history(page, session)).turns.at(-1)?.turn.state.state, {
        timeout: 30_000,
      })
      .toBe('completed');
    await changeMode(page, session, 'workspace_read_write');
    armed = true;
    const instruction = '新建 ' + target + ' 并核对修改结果。';
    await submit(page, session, instruction);
    await expect
      .poll(() => model!.requests.some((r) => r.turn === writer && r.step === lastStep), {
        timeout: 60_000,
      })
      .toBe(true);
    expect(await readFile(path, 'utf8')).toContain('synthetic field journal');
    expect((await overview(page)).usage).toMatchObject({
      tasks: 1,
      protected: 1,
      reclaimable_tasks: 0,
    });
    await page.getByRole('button', { name: '停止当前任务' }).click();
    await expect
      .poll(
        async () => {
          const projection = await history(page, session);
          return !projection.active && projection.turns.at(-1)?.turn.state.state;
        },
        { timeout: 30_000 },
      )
      .toBe('cancelled');
    const stopped = (await history(page, session)).turns.at(-1)!;
    expect(stopped.turn.turn_task_id).toBe(writer);
    if (uncertain) await interruptFixtureCommand(root, stopped.turn.agent_run_id);
    const interrupted = await overview(page);
    expect(interrupted.usage).toMatchObject({ tasks: 1, protected: 1, reclaimable_tasks: 0 });
    const refused = await page.evaluate(
      async (input) => {
        const r = await window.aura.v1.storage!.updateCheckpoints({
          expected_revision: input.rev,
          change: { action: 'remove', session_id: input.id, root_user_event_id: input.root },
        });
        return r.ok;
      },
      { id: session, root: stopped.turn.root_user_event_id, rev: interrupted.revision },
    );
    expect(refused).toBe(false);
    if (later) {
      for (let n = 1; n <= 5; n++) {
        const change =
          '补充要求第' + n + '条，' + '请保留随后的编辑和批注，核对当前草稿后再继续。'.repeat(8);
        await submit(page, session, change);
        await expect
          .poll(
            async () => {
              const now = await history(page, session);
              return (
                !now.active && now.turns.length === n + 2 && now.turns.at(-1)?.turn.state.state
              );
            },
            { timeout: 30000 },
          )
          .toBe('completed');
      }
      await selectFixtureNight(root, app, page);
      await page.getByRole('button', { name: '返回会话', exact: true }).click();
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await app.evaluate(({ BrowserWindow }) => {
        const win = BrowserWindow.getAllWindows()[0]!;
        win.setSize(850, 560);
        win.webContents.setZoomFactor(1.25);
      });
    }
    const turn = page.locator('.agent-turn').filter({ hasText: instruction });
    const inspect = turn.getByRole('button', { name: '查看改动' });
    await expect(inspect).toBeVisible();
    await expect(turn.getByRole('button', { name: '继续', exact: true })).toBeVisible();
    if (uncertain) {
      const sent = model.requests.length;
      const button = page.locator('.agent-continue-composer .send-button');
      const notice = page.locator('.agent-continue-composer [role="alert"]');
      const inline = turn.locator('.agent-continue [role="alert"]');
      const editor = page.locator('.composer textarea').first();
      const refuse = async () => {
        await button.click();
        await expect(notice).toContainText('操作的结果待核对');
        await expect(button).toBeEnabled();
      };
      const checkPlacement = async () => {
        await expect(notice).toBeInViewport({ ratio: 1 });
        const frame = await page.locator('.composer').boundingBox();
        const tip = await notice.boundingBox();
        expect(tip!.y + tip!.height).toBeLessThanOrEqual(frame!.y);
        expect(tip!.x).toBeGreaterThanOrEqual(frame!.x);
        expect(tip!.x + tip!.width).toBeLessThanOrEqual(frame!.x + frame!.width);
      };
      await refuse();
      await checkPlacement();
      const close = notice.getByRole('button', { name: '关闭提示' });
      const box = await close.boundingBox();
      expect(box!.width).toBeGreaterThanOrEqual(26);
      expect(box!.height).toBeGreaterThanOrEqual(26);
      await capture('continue-notice.png');
      await close.click();
      await expect(notice).toHaveCount(0);
      await expect(button).toBeFocused();
      await refuse();
      await editor.click();
      await expect(notice).toHaveCount(0);
      await expect(editor).toBeFocused();
      await turn.getByRole('button', { name: '继续', exact: true }).click();
      await expect(inline).toContainText('操作的结果待核对');
      await refuse();
      await expect(inline).toHaveCount(0);
      await page.keyboard.press('Escape');
      await expect(notice).toHaveCount(0);
      await app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows()[0]!.setSize(840, 590),
      );
      await refuse();
      await checkPlacement();
      await capture('continue-narrow.png');
      const start = Date.now();
      await expect(notice).toHaveCount(0, { timeout: 10_000 });
      const dismissedAfterMs = Date.now() - start;
      await capture('continue-expired.png');
      await app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows()[0]!.setSize(1220, 820),
      );
      const snapshot = await history(page, session);
      expect(snapshot.active).toBeFalsy();
      expect(snapshot.turns.at(-1)!.turn.turn_task_id).toBe(writer);
      expect(model.requests).toHaveLength(sent);
      console.log(
        'continue_notice',
        JSON.stringify({
          dismissedAfterMs,
          close: box,
          extraRequests: model.requests.length - sent,
        }),
      );
    }
    await inspect.focus();
    // A window resize can still move the control between focus and Enter.
    // Compare the dialog with the actual activation point, before React opens it.
    const activation = await inspect.evaluateHandle((button) => {
      const origin = { x: NaN, y: NaN, width: 0, height: 0 };
      button.addEventListener(
        'click',
        () => {
          const { x, y, width, height } = button.getBoundingClientRect();
          Object.assign(origin, { x, y, width, height });
        },
        { once: true, capture: true },
      );
      return origin;
    });
    await inspect.press('Enter');
    const trigger = await activation.jsonValue();
    await activation.dispose();
    expect(trigger.width).toBeGreaterThan(0);
    expect(trigger.height).toBeGreaterThan(0);
    const dialog = page.getByRole('dialog', { name: '查看改动' });
    const motion = await dialog.evaluate((node) => {
      const style = getComputedStyle(node);
      return {
        name: style.animationName,
        x: parseFloat(style.getPropertyValue('--dialog-from-x')) + innerWidth / 2,
        y: parseFloat(style.getPropertyValue('--dialog-from-y')) + innerHeight / 2,
      };
    });
    if (!later) {
      expect(motion.name).toBe('dialog-from-control');
      expect(motion.x).toBeCloseTo(trigger.x + trigger.width / 2, 0);
      expect(motion.y).toBeCloseTo(trigger.y + trigger.height / 2, 0);
    } else {
      expect(motion.name).not.toBe('dialog-from-control');
    }
    console.log('opening_origin', JSON.stringify({ trigger, motion }));
    const apply = dialog.getByRole('button', {
      name: uncertain ? '仅回退所选改动' : '回退所选改动并继续',
    });
    const selected = dialog.getByRole('checkbox', { name: target });
    if (later) {
      await expect(dialog.getByText(/此后还有 5 轮/u)).toBeVisible();
      await dialog.locator('.continuation-meter > summary').click();
      await dialog.evaluate(async (node) => {
        await Promise.allSettled(node.getAnimations().map((animation) => animation.finished));
      });
      const layout = await dialog.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        const list = node.querySelector('.turn-change-list')!.getBoundingClientRect();
        const actions = node.querySelector('footer')!.getBoundingClientRect();
        return {
          width: innerWidth,
          height: innerHeight,
          pixelRatio: devicePixelRatio,
          widthOverflow: node.scrollWidth - node.clientWidth,
          fileHeight: list.height,
          clippedBy: Math.max(
            0,
            actions.bottom - Math.min(rect.bottom, innerHeight),
            actions.right - Math.min(rect.right, innerWidth),
          ),
        };
      });
      console.log('continuation_compact', JSON.stringify(layout));
      await capture('restore-narrow.png');
      expect(layout.clippedBy).toBeLessThanOrEqual(1);
      expect(layout.widthOverflow).toBeLessThanOrEqual(1);
      expect(layout.fileHeight).toBeGreaterThan(0);
      await dialog.locator('.continuation-meter > summary').hover();
      await page.mouse.wheel(0, 1600);
      await expect(selected).toBeInViewport();
      await expect(apply).toBeInViewport();
    }
    await expect(selected).toBeVisible();
    await expect(selected, await dialog.innerText()).toBeEnabled();
    await expect(selected).not.toBeChecked();
    await expect(dialog.getByRole('checkbox', { name: 'personal.txt' })).toHaveCount(0);
    await expect(apply).toBeDisabled();
    await expect(dialog.getByText(/继续时默认保留当前文件/u)).toHaveCount(0);
    const pane = dialog.getByRole('region', { name: '回退预览' });
    const files = dialog.getByRole('list', { name: '本次文件改动' });
    await expect(pane.locator('pre')).toContainText('synthetic field journal');
    const [left, right] = await Promise.all([files.boundingBox(), pane.boundingBox()]);
    expect(left!.x + left!.width).toBeLessThanOrEqual(right!.x + 1);
    if (scenario === 'resume') {
      const patch = await pane.locator('pre').boundingBox();
      expect(right!.height).toBeLessThan(240);
      expect(patch!.height).toBeGreaterThan(72);
    }
    await expect(pane).toBeInViewport();
    if (uncertain) {
      await expect(dialog.getByRole('button', { name: /并继续/u })).toHaveCount(0);
      await files.getByRole('checkbox', { name: extra }).focus();
      await expect(pane.locator('pre')).toContainText('display: grid');
      await expect(dialog.getByRole('checkbox', { name: extra })).not.toBeChecked();
      await expect(selected).not.toBeChecked();
    }
    await files.getByText(target, { exact: true }).hover();
    await expect(dialog.locator('pre')).toContainText('synthetic field journal');
    await expect(dialog.locator('pre [data-side]').last()).toBeInViewport({
      ratio: 0.8,
      timeout: 3000,
    });
    const divider = dialog.getByRole('separator', { name: '调整文件列表宽度' });
    const handle = await divider.boundingBox();
    await page.mouse.move(handle!.x + handle!.width / 2, handle!.y + handle!.height / 2);
    await page.mouse.down();
    await page.mouse.move(right!.x + right!.width - 4, handle!.y + handle!.height / 2, {
      steps: 8,
    });
    await page.mouse.up();
    expect(await divider.getAttribute('aria-valuenow')).toBe(
      await divider.getAttribute('aria-valuemax'),
    );
    expect((await files.boundingBox())!.width).toBeGreaterThan(left!.width);
    expect((await pane.boundingBox())!.width).toBeGreaterThan(right!.width * 0.55);
    await divider.press('Home');
    expect(await divider.getAttribute('aria-valuenow')).toBe(
      await divider.getAttribute('aria-valuemin'),
    );
    await divider.press('Shift+ArrowRight');
    const colors = await dialog.locator('pre [data-side]').evaluateAll((rows) =>
      rows.map((row) => {
        const style = getComputedStyle(row);
        return {
          side: row.getAttribute('data-side'),
          ink: style.color,
          paper: style.backgroundColor,
        };
      }),
    );
    expect(new Set(colors.map((row) => row.side))).toEqual(new Set(['added', 'removed']));
    const contrasts = colors.map((row) => ({ ...row, ratio: contrast(row.ink, row.paper) }));
    const duration = await dialog.evaluate(
      (element) => getComputedStyle(element).animationDuration,
    );
    console.log('continuation_style', JSON.stringify({ later, contrasts, duration }));
    for (const row of contrasts) expect(row.ratio).toBeGreaterThanOrEqual(4.5);
    if (later) expect(parseFloat(duration)).toBeLessThan(0.02);
    await files.getByText(target, { exact: true }).click();
    await expect(selected).toBeChecked();
    await expect(apply).toBeEnabled();
    if (!uncertain)
      await expect(dialog.getByRole('button', { name: '保留当前文件并继续' })).toBeVisible();
    expect(
      await dialog.evaluate((node) => node.scrollWidth - node.clientWidth),
    ).toBeLessThanOrEqual(1);
    await capture('restore-preview.png');
    await apply.click();
    if (uncertain) {
      await expect(dialog.getByText('已回退 1 项')).toBeVisible();
      await expect(selected).toBeEnabled();
      await expect(selected).not.toBeChecked();
      await expect(dialog.getByRole('button', { name: '重新应用所选改动' })).toBeDisabled();
      await expect(dialog.getByRole('checkbox', { name: extra })).not.toBeChecked();
      expect(await absent(path)).toBe(true);
      expect(await readFile(join(workspace, extra), 'utf8')).toBe('main { display: grid; }\n');
      expect(await readFile(kept, 'utf8')).toBe('unstaged edits\n');
      expect((await git(['show', ':personal.txt'])).stdout).toBe('staged draft\n');
      const state = await history(page, session);
      expect(state.active).toBeFalsy();
      expect(state.turns.at(-1)?.turn.turn_task_id).toBe(writer);
      expect(state.turns.at(-1)?.turn.state.state).toBe('cancelled');
      await dialog.getByRole('button', { name: '重新核对' }).click();
      await expect(dialog.getByText('已回退', { exact: true })).toBeVisible();
      await expect(dialog.getByRole('button', { name: /并继续/u })).toHaveCount(0);
      await expect(page.locator('vite-error-overlay')).toHaveCount(0);
      await capture('restore-paused.png');
      expect(model.errors).toEqual([]);
      expect(faults).toEqual([]);
      console.log(
        'files_only',
        JSON.stringify({ url: page.url(), title: await page.title(), faults, left, right }),
      );
      return;
    }
    await expect(dialog).toHaveCount(0, { timeout: 30_000 });
    await expect
      .poll(
        async () => {
          const projection = await history(page, session);
          const latest = projection.turns.at(-1)!;
          return (
            !projection.active &&
            latest.turn.turn_task_id !== writer &&
            latest.source?.kind === 'recover' &&
            latest.turn.state.state
          );
        },
        { timeout: 60_000 },
      )
      .toBe('completed');
    const result = await history(page, session);
    expect(
      result.turns.filter((row) => row.turn.root_user_event_id === stopped.turn.root_user_event_id),
    ).toHaveLength(2);
    expect(result.turns.at(-1)?.source?.kind).toBe('recover');
    await expect(page.locator('.agent-user-message').filter({ hasText: instruction })).toHaveCount(
      1,
    );
    expect((await overview(page)).usage).toMatchObject({
      tasks: 1,
      protected: 0,
      reclaimable_tasks: 0,
    });
    expect(writes).toBe(1);
    expect(await absent(path)).toBe(true);
    expect(await readFile(kept, 'utf8')).toBe('unstaged edits\n');
    expect((await git(['show', ':personal.txt'])).stdout).toBe('staged draft\n');
    expect((await git(['ls-files'])).stdout.trim()).toBe('personal.txt');
    expect(await absent(join(workspace, '.git/refs/heads/main'))).toBe(true);
    expect(model.errors).toEqual([]);
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    await capture('restore-continued.png');
    if (!later) {
      // Charge the profile as if concurrent approved publications had already
      // reserved its remaining headroom. Only touch the isolated fixture DB.
      const db = await fixtureIndex(root);
      try {
        const used = db
          .prepare('UPDATE receipts SET reserved=? WHERE session=?')
          .run(2048 * 1024 * 1024, session);
        expect(used.changes).toBe(1);
      } finally {
        db.close();
      }
      capacityProbe = true;
      writer = undefined;
      await submit(page, session, '模拟剩余额度不足时再次创建同一份记录。');
      await expect
        .poll(
          async () => {
            const state = await history(page, session);
            return !state.active && state.turns.at(-1)?.turn.turn_task_id === writer && !!writer;
          },
          { timeout: 60000 },
        )
        .toBe(true);
      expect(await absent(path)).toBe(true);
      expect(writes).toBe(2);
      const failures = await page.evaluate(async (session_id) => {
        const result = await window.aura.v1.readAgentToolActivity({
          session_id,
          before_call_id: null,
          limit: 8,
        });
        if (!result.ok) throw new Error(result.error.message);
        return result.value.calls.map((call) => call.summary.error_code).filter(Boolean);
      }, session);
      console.log(
        'checkpoint_capacity',
        JSON.stringify({ failures, writes, fileStillAbsent: true }),
      );
      expect(failures).toContain('fs.checkpoint_full');
    }
    console.log(
      'continuation_ui',
      JSON.stringify({
        url: page.url(),
        title: await page.title(),
        faults,
        viewport: await page.evaluate(() => [innerWidth, innerHeight, devicePixelRatio]),
        requests: model.requests.map(({ turn, step }) => ({ writer: turn === writer, step })),
      }),
    );
    expect(faults).toEqual([]);
  } finally {
    await current?.app.close();
    await model?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}
