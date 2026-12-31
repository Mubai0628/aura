import { expect, test } from '@playwright/test';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { promisify } from 'node:util';
import { prepare } from './checkpoint-fixture';
import { absent, changeMode, history, launch, submit } from './s06/harness';
import { armReadOnlyWrite } from './s06/setup';
import { writeProvider } from './s06-file-write-provider.mjs';

// Stop only the Core we spawned, while its test command has started but not exited.
// The real startup, recovery episode and execution receipts must drive the review.
async function interruptChild(root: string, main: number) {
  const folders = join(root, 'Local', 'Aura', 'namespaces');
  const [ns, ...other] = await readdir(folders);
  expect(other).toEqual([]);
  const folder = join(folders, ns!);
  const records = await readFile(join(folder, 'logs', 'main.jsonl'), 'utf8');
  const child = records
    .split('\n')
    .slice(0, -1)
    .filter(Boolean)
    .map((line) => JSON.parse(line) as { event: string; fields: { pid: number } })
    .findLast((row) => row.event === 'core_image')?.fields.pid;
  if (!child || !Number.isSafeInteger(child) || !Number.isSafeInteger(main))
    throw Error('fixture process missing');
  await promisify(execFile)(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      `$ErrorActionPreference='Stop'
     $p=Get-Process -Id ${child}
     $null=$p.Handle
     $c=Get-CimInstance Win32_Process -Filter "ProcessId=${child}"
     if($c.ParentProcessId -ne ${main} -or $p.ProcessName -ne 'aura-core' -or $p.HasExited -or
        !$c.CommandLine.Contains($env:AURA_REVIEW_TEST_ROOT)) {
         throw "fixture Core mismatch, parent=$($c.ParentProcessId) expected=${main} name=$($p.ProcessName) hasExited=$($p.HasExited)"
     }
     $p.Kill()
     $p.WaitForExit()`,
    ],
    { windowsHide: true, env: { ...process.env, AURA_REVIEW_TEST_ROOT: root } },
  );
  return join(folder, 'data', 'v2-execution', 'aura-v2.db');
}

function receipts(file: string, session: string) {
  const db = new DatabaseSync(file, { readOnly: true, timeout: 5000 });
  try {
    const counts = db
      .prepare(
        `SELECT count(*) runs,
      sum(o.state='unknown' AND json_extract(r.payload,'$.side_effect')='unknown') unresolved
      FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
      JOIN operations o ON o.id=c.operation_id JOIN execution_results r ON r.operation_id=o.id
      WHERE b.session_id=? AND o.kind='shell.powershell'`,
      )
      .get(session);
    const reviewed = db
      .prepare(`SELECT count(*) AS n FROM events WHERE kind='agent.interruption_reviewed'`)
      .get()?.n;
    return { ...counts, reviewed };
  } finally {
    db.close();
  }
}

// eslint-disable-next-line no-empty-pattern -- A real local Core, runner, file checkpoint and Electron with a scripted model.
test('a lost shell exit can be reviewed and continued once without repeating the command', async ({}, info) => {
  test.setTimeout(210_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-interruption-'));
  const workspace = join(root, 'repo');
  const path = join(workspace, 'index.html');
  const effect = join(workspace, 'checks.txt');
  const initial = '<!doctype html>\n<title>本地预览</title>\n';
  const edited = initial + '<!-- 保留人工修改 -->\n';
  const script = 'Add-Content -Path checks.txt -Value started\nStart-Sleep -Seconds 16';
  let current: Awaited<ReturnType<typeof launch>> | undefined;
  let model: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    const { profile } = await prepare(root, workspace);
    let armed = false;
    let source: string | undefined;
    model = await writeProvider({
      path: 'index.html',
      text: initial,
      finalText: '已核对当前的 index.html，保留了你的修改。上次命令的结果仍未知。',
      planAction(request, write) {
        if (armed) {
          source ??= request.turn;
          if (request.turn === source) {
            if (request.step === 0) return write;
            if (request.step === 1) return { tool: 'shell.powershell', arguments: { script } };
          } else {
            // A model can still try the same action despite the handoff. Even changing the timeout must not execute it again.
            if (request.step === 0)
              return { tool: 'shell.powershell', arguments: { script, timeout_ms: 32000 } };
            if (request.step === 1) return { tool: 'fs.read', arguments: { path: 'index.html' } };
          }
        }
        return { tool: null, arguments: {} };
      },
    });
    current = await launch(root, { AURA_GIT_TEST_PROFILE: profile });
    const { app, page } = current;
    const errors: string[] = [];
    page.on('pageerror', (e) => errors.push(e.message));
    const capture = async (name: string) => {
      const bytes = await app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(bytes));
    };
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.setSize(1180, 820));
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: '本地页面',
      text: '准备好后开始。',
    });
    expect(setup.error).toBeUndefined();
    const session = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await expect
      .poll(async () => (await history(page, session)).turns.at(-1)?.turn.state.state, {
        timeout: 30000,
      })
      .toBe('completed');
    await changeMode(page, session, 'workspace_read_write');
    armed = true;
    const instruction = '创建 index.html 并核对页面。';
    await submit(page, session, instruction);
    await expect
      .poll(() => readFile(effect, 'utf8').catch(() => ''), { timeout: 35000 })
      .toContain('started');
    const db = await interruptChild(root, await app.evaluate(() => process.pid));
    await expect
      .poll(
        async () => {
          try {
            return (await history(page, session)).turns.at(-1)?.turn.state.state;
          } catch {
            return 'restarting';
          }
        },
        { timeout: 60000 },
      )
      .toBe('recovery_required');
    const stopped = (await history(page, session)).turns.at(-1)!.turn;
    expect(stopped.turn_task_id).toBe(source);
    expect(stopped.state).toMatchObject({ reason: 'agent.core_restarted' });
    expect(receipts(db, session)).toMatchObject({ runs: 1, unresolved: 1, reviewed: 0 });
    const sent = model.requests.length;
    const composer = page.locator('.agent-continue-composer .send-button');
    const turn = page.locator('.agent-turn').filter({ hasText: instruction });
    const inline = turn.getByRole('button', { name: '继续', exact: true });
    await expect(composer).toBeVisible();
    const origin = await composer.boundingBox();
    await composer.click();
    const dialog = page.getByRole('dialog', { name: '核对中断操作' });
    const confirm = dialog.getByRole('button', { name: '按当前进度继续' });
    await expect(dialog).toBeVisible();
    const start = await dialog.evaluate((node) => {
      const style = getComputedStyle(node);
      return {
        name: style.animationName,
        x: parseFloat(style.getPropertyValue('--dialog-from-x')) + innerWidth / 2,
        y: parseFloat(style.getPropertyValue('--dialog-from-y')) + innerHeight / 2,
      };
    });
    expect(start.name).toBe('dialog-from-control');
    expect(start.x).toBeCloseTo(origin!.x + origin!.width / 2, 0);
    expect(start.y).toBeCloseTo(origin!.y + origin!.height / 2, 0);
    await expect(dialog.getByText('index.html', { exact: true })).toBeVisible();
    await expect(dialog.getByText(/Add-Content/u)).toBeVisible();
    if (await dialog.getByText(/仍在运行/u).isVisible()) {
      await expect(confirm).toHaveCount(0);
      await expect
        .poll(
          async () => {
            await dialog.getByRole('button', { name: '重新核对' }).click();
            await expect(dialog.getByText('index.html', { exact: true })).toBeVisible();
            return confirm.isVisible();
          },
          { timeout: 24000, intervals: [900, 2000] },
        )
        .toBe(true);
    }
    await expect(confirm).toBeEnabled();
    await dialog.evaluate(async (node) => {
      await Promise.allSettled(node.getAnimations().map((a) => a.finished));
    });
    await capture('review');
    await dialog.getByRole('button', { name: '取消' }).click();
    await expect(dialog).toHaveCount(0);
    await expect(composer).toBeFocused();
    expect(model.requests).toHaveLength(sent);
    expect(receipts(db, session)).toMatchObject({ runs: 1, unresolved: 1, reviewed: 0 });
    await turn.getByRole('button', { name: '查看改动' }).click();
    const files = page.getByRole('dialog', { name: '查看改动' });
    const check = files.getByRole('button', { name: '核对后继续' });
    const select = files.getByRole('checkbox', { name: 'index.html' });
    await files.getByText('index.html', { exact: true }).first().click();
    await expect(select).toBeChecked();
    await expect(check).toBeDisabled();
    await files.getByRole('button', { name: '仅回退所选改动' }).click();
    await expect(files.getByText('已回退 1 项')).toBeVisible();
    expect(await absent(path)).toBe(true);
    await check.click();
    await expect(dialog.getByText('已回退', { exact: true })).toBeVisible();
    await dialog.getByText('index.html', { exact: true }).click();
    await expect(select).not.toBeChecked();
    await select.check();
    await files.getByRole('button', { name: '重新应用所选改动' }).click();
    await expect(files.getByText('已重新应用 1 项')).toBeVisible();
    expect(await readFile(path, 'utf8')).toBe(initial);
    await expect(check).toBeEnabled();
    await capture('file-review');
    await check.click();
    await expect(confirm).toBeEnabled();
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    expect(model.requests).toHaveLength(sent);
    expect(receipts(db, session)).toMatchObject({ runs: 1, unresolved: 1, reviewed: 0 });
    await inline.click();
    await expect(confirm).toBeEnabled();
    await writeFile(path, edited);
    await confirm.click();
    await expect(dialog.getByRole('alert')).toContainText('重新核对');
    await expect(confirm).toHaveCount(0);
    expect(model.requests).toHaveLength(sent);
    await capture('stale');
    await dialog.getByRole('button', { name: '重新核对' }).click();
    await expect(confirm).toBeEnabled();
    await app.evaluate(({ BrowserWindow }) => {
      const win = BrowserWindow.getAllWindows()[0]!;
      win.setSize(850, 560);
      win.webContents.setZoomFactor(1.25);
    });
    await expect
      .poll(() =>
        dialog.evaluate((node) => {
          const r = node.getBoundingClientRect();
          const button = node.querySelector('footer')!.getBoundingClientRect();
          return Math.ceil(
            Math.max(
              node.scrollWidth - node.clientWidth,
              button.bottom - innerHeight,
              button.right - innerWidth,
              button.bottom - r.bottom,
              button.right - r.right,
            ),
          );
        }),
      )
      .toBeLessThanOrEqual(1);
    await capture('compact');
    await app.evaluate(({ BrowserWindow }) => {
      const win = BrowserWindow.getAllWindows()[0]!;
      win.webContents.setZoomFactor(1);
      win.setSize(1180, 820);
    });
    await confirm.click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await history(page, session)).turns.at(-1)?.turn.state.state, {
        timeout: 40000,
      })
      .toBe('completed');
    const seen = (await history(page, session)).turns;
    expect(seen).toHaveLength(3);
    expect(seen.at(-1)?.turn.root_user_event_id).toBe(stopped.root_user_event_id);
    expect(seen.at(-1)?.user_messages).toHaveLength(0);
    const continuation = model.requests.slice(sent);
    expect(continuation).toHaveLength(3);
    expect(JSON.stringify(continuation[0]?.messages)).toContain('skip_reviewed_commands');
    expect(JSON.stringify(continuation[1]?.messages)).toContain('本次未重复执行');
    expect(JSON.stringify(continuation[2]?.messages)).toContain('保留人工修改');
    expect(await readFile(path, 'utf8')).toBe(edited);
    expect((await readFile(effect, 'utf8')).match(/started/g)).toHaveLength(1);
    expect(receipts(db, session)).toEqual({ runs: 1, unresolved: 1, reviewed: 1 });
    expect(errors).toEqual([]);
    expect(model.errors).toEqual([]);
    await expect(page.getByText(/已核对当前的 index.html/u).last()).toBeVisible();
    await capture('continued');
    console.log(
      'interrupted command',
      receipts(db, session),
      'one successor, independent file read, user edits preserved',
    );
  } finally {
    await current?.app.close();
    await model?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
  }
});
