import { expect, test, type Page } from '@playwright/test';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { prepare } from './checkpoint-fixture';
import { armReadOnlyWrite } from './s06/setup';
import { absent, changeMode, history, launch, submit } from './s06/harness';
import { writeProvider, type ProviderAction } from './s06-file-write-provider.mjs';

async function completed(page: Page, session: string, count: number) {
  await expect
    .poll(
      async () => {
        const view = await history(page, session);
        return !view.active && view.turns.length === count && view.turns.at(-1)?.turn.state.state;
      },
      { timeout: 40_000 },
    )
    .toBe('completed');
}

const create = (path: string, text: string): ProviderAction => ({
  tool: 'fs.write',
  arguments: { path, text, expected: { expected_kind: 'absent' } },
});

// eslint-disable-next-line no-empty-pattern -- Test a real desktop, Git and Core with a local deterministic model.
test('completed turn restores, reopens, reapplies, and rewinds a selected suffix before editing', async ({}, info) => {
  test.setTimeout(240_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-edit-changes-'));
  const workspace = join(root, 'repo');
  const file = join(workspace, 'index.html');
  const style = join(workspace, 'layout.css');
  let host: Awaited<ReturnType<typeof launch>> | undefined;
  let provider: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    const { profile, kept, git } = await prepare(root, workspace);
    const staged = (await git(['ls-files', '--stage'])).stdout;
    const faults: string[] = [];
    const launchProfile = async () => {
      host = await launch(root, { AURA_GIT_TEST_PROFILE: profile });
      host.page.on('pageerror', (err) => faults.push(err.message));
      host.page.on('console', (msg) => {
        if (['error', 'warning'].includes(msg.type())) faults.push(msg.text());
      });
      await host.app.evaluate(({ BrowserWindow }) =>
        BrowserWindow.getAllWindows()[0]!.setContentSize(1280, 860),
      );
      return host.page;
    };
    const capture = async (name: string) => {
      await host!.page.getByRole('dialog').evaluate(async (node) => {
        await Promise.allSettled(
          node
            .getAnimations({ subtree: true })
            .filter((a) => a.effect?.getTiming().iterations !== Infinity)
            .map((a) => a.finished),
        );
        await new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        );
      });
      const image = await host!.app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(image));
    };
    let action: ProviderAction | undefined;
    provider = await writeProvider({
      path: 'index.html',
      text: '',
      finalText: '已完成本次记录。',
      planAction(request) {
        if (!request.step && action) {
          const next = action;
          action = undefined;
          return next;
        }
        return { tool: null, arguments: {} };
      },
    });
    let page = await launchProfile();
    const setup = await armReadOnlyWrite(page, workspace, provider.url, {
      title: '编辑回退',
      text: '保留页面标题。',
    });
    expect(setup.error).toBeUndefined();
    const session = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await completed(page, session, 1);
    await changeMode(page, session, 'workspace_read_write');
    const original = '创建一个本地页面。';
    const later = '添加布局样式。';
    const edited = '改用卡片列表，保留后面的样式文件。';
    const html = '<main>本地记录</main>\n';
    const css = 'main { padding: 16px; }\n';
    action = create('index.html', html);
    await submit(page, session, original);
    await completed(page, session, 2);
    action = create('layout.css', css);
    await submit(page, session, later);
    await completed(page, session, 3);
    expect(await readFile(file, 'utf8')).toBe(html);
    expect(await readFile(style, 'utf8')).toBe(css);
    const starts = provider.requests.length;
    const id = (await history(page, session)).turns[1]!.turn.turn_task_id;
    const turn = () => page.locator(`.agent-turn[data-turn-id="${id}"]`);
    const inspect = () => turn().getByRole('button', { name: '查看改动' });
    const review = () => page.getByRole('dialog', { name: '查看改动' });
    await inspect().click();
    await expect(review().getByText('index.html', { exact: true })).toBeVisible();
    await expect(review().getByText('layout.css', { exact: true })).toHaveCount(0);
    await expect(review().getByRole('button', { name: /继续/u })).toHaveCount(0);
    await review().getByRole('checkbox', { name: '全选文件' }).check();
    await capture('completed');
    await review().getByRole('button', { name: '回退所选改动' }).click();
    await expect(review().getByText('已回退 1 项')).toBeVisible({ timeout: 20000 });
    expect(await absent(file)).toBe(true);
    expect(await readFile(style, 'utf8')).toBe(css);
    await review().getByRole('button', { name: '关闭' }).click();
    await host!.app.close();
    host = undefined;

    page = await launchProfile();
    await page.locator('.session-row').first().click();
    await completed(page, session, 3);
    await inspect().click();
    const forward = review().getByRole('region', { name: '重新应用预览' });
    await expect(forward.locator('pre')).toContainText('+<main>本地记录</main>');
    await review().getByText('已回退', { exact: true }).click();
    await capture('reapply');
    await review().getByRole('button', { name: '重新应用所选改动' }).click();
    await expect(review().getByText('已重新应用 1 项')).toBeVisible({ timeout: 20000 });
    expect(await readFile(file, 'utf8')).toBe(html);
    expect(provider.requests).toHaveLength(starts);
    await review().getByRole('button', { name: '关闭' }).click();
    await turn().getByRole('button', { name: '编辑消息' }).click();
    const editor = turn().getByRole('textbox', { name: '编辑消息' });
    await editor.fill(edited);
    const send = turn().getByRole('button', { name: '发送', exact: true });
    const choose = async () => {
      await send.click();
      await page.getByRole('menuitem', { name: '回退并发送' }).click();
    };
    await choose();
    const dialog = page.getByRole('dialog', { name: '回退并发送' });
    await expect(dialog.getByText(later, { exact: true })).toBeVisible();
    const all = dialog.getByRole('checkbox', { name: '全选文件' });
    await all.check();
    await expect(dialog.getByText('已选 2 项')).toBeVisible();
    await dialog.getByRole('button', { name: '返回编辑' }).click();
    await expect(editor).toHaveValue(edited);
    expect(await readFile(file, 'utf8')).toBe(html);
    expect(await readFile(style, 'utf8')).toBe(css);
    await expect(page.locator('.session-row')).toHaveCount(1);
    await choose();
    await expect(all).not.toBeChecked();
    await all.check();
    const row = dialog.getByRole('listitem').filter({ hasText: 'layout.css' });
    const rowBox = await row.boundingBox();
    await row.click({ position: { x: rowBox!.width * 0.64, y: rowBox!.height / 2 } });
    await expect(dialog.getByRole('checkbox', { name: 'layout.css' })).not.toBeChecked();
    await expect(dialog.getByRole('checkbox', { name: 'index.html' })).toBeChecked();
    await expect(dialog.getByText('已选 1 项')).toBeVisible();
    await dialog.getByText('index.html', { exact: true }).hover();
    await expect(dialog.getByRole('region', { name: '回退预览' })).toContainText('本地记录');
    await capture('rewind-suffix');
    const column = page.locator('.agent-conversation');
    await dialog.getByRole('button', { name: '回退并发送' }).click();
    await expect(column.getByRole('note', { name: '分支起点' })).toBeVisible({ timeout: 30000 });
    await expect(column).not.toHaveAttribute('data-session-id', session);
    const branch = await column.getAttribute('data-session-id');
    expect(branch).toBeTruthy();
    await completed(page, branch!, 2);
    const result = await history(page, branch!);
    expect(result.turns[0]?.imported).toBe(true);
    expect(result.turns[1]?.user_messages[0]?.text).toBe(edited);
    expect(provider.requests).toHaveLength(starts + 1);
    expect(await absent(file)).toBe(true);
    expect(await readFile(style, 'utf8')).toBe(css);
    await page.getByRole('button', { name: '打开原会话' }).click();
    await expect(column).toHaveAttribute('data-session-id', session);
    await expect(turn()).toBeVisible();
    expect((await history(page, session)).turns).toHaveLength(3);
    expect((await git(['ls-files', '--stage'])).stdout).toBe(staged);
    expect(await readFile(kept, 'utf8')).toBe('unstaged edits\n');
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    expect(provider.errors).toEqual([]);
    expect(faults).toEqual([]);
    console.log(
      'rewind_files',
      JSON.stringify({
        url: page.url(),
        title: await page.title(),
        faults,
        originalTurns: 3,
        branchTurns: 2,
        filesReverted: 1,
        filesRetained: 1,
        extraMessages: provider.requests.length - starts,
      }),
    );
  } finally {
    await host?.app.close();
    await provider?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
