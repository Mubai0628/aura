import { expect, test, type Page, type Locator } from '@playwright/test';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { prepare } from './checkpoint-fixture';
import { contrast } from './color-contrast';
import { selectFixtureNight } from './fixture-night';
import { stubMainClipboard, copiedThroughMain } from './l10-12/main-clipboard';
import { armReadOnlyWrite } from './s06/setup';
import { history, launch, changeMode } from './s06/harness';
import { writeProvider } from './s06-file-write-provider.mjs';

const first = '请保留流程图的蓝色主题。';
const question = '把导出格式改为 PDF，补上使用说明。';
const later = '后续补充内容只在原会话保留。';
const replacement = '改为导出 SVG。\n请保留原来的标题。';
const draft = '这里保留我尚未发送的草稿。';
const reply = '已经记录这一步的要求。';

async function completed(page: Page, session: string, count: number) {
  await expect
    .poll(
      async () => {
        const view = await history(page, session);
        return !view.active && view.turns.length === count && view.turns.at(-1)?.turn.state.state;
      },
      { timeout: 40000 },
    )
    .toBe('completed');
}
async function position(button: Locator) {
  const rect = await button.boundingBox();
  if (!rect) throw Error('Missing action');
  return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
}
const opacity = (node: Locator) => node.evaluate((e) => Number(getComputedStyle(e).opacity));

async function proximity(page: Page, buttons: Locator) {
  const first = buttons.first();
  await first.scrollIntoViewIfNeeded();
  const viewport = await page.locator('.conversation-scroll').boundingBox();
  const point = await position(first);
  const direction = point.x - viewport!.x > 128 ? -1 : 1;
  const edge = direction === -1 ? first : buttons.last();
  const center = await position(edge);
  const move = (delta: number) => page.mouse.move(center.x + direction * delta, center.y);
  await move(134);
  await expect.poll(() => opacity(first)).toBeLessThan(0.55);
  const far = await opacity(first);
  await move(65);
  await expect.poll(() => opacity(first)).toBeGreaterThan(0.6);
  await expect.poll(() => opacity(first)).toBeLessThan(0.89);
  const middle = await opacity(first);
  await move(0);
  await expect.poll(() => opacity(first)).toBe(1);
  const layout = await buttons.evaluateAll((nodes) =>
    nodes.map((b) => {
      const s = getComputedStyle(b);
      return {
        background: s.backgroundColor,
        outline: s.borderWidth,
        shadow: s.boxShadow,
        width: b.clientWidth,
      };
    }),
  );
  for (const button of layout) {
    expect(button).toMatchObject({
      background: 'rgba(0, 0, 0, 0)',
      outline: '0px',
      shadow: 'none',
    });
    expect(button.width).toBeGreaterThanOrEqual(24);
  }
  console.log('distance', JSON.stringify({ far, middle, near: await opacity(first), layout }));
}

// eslint-disable-next-line no-empty-pattern -- Isolated Windows profile with Electron, Core and a deterministic local provider.
test('editing a question stays in place, preserves the draft and branches before that input', async ({}, info) => {
  test.setTimeout(240000);
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-rewind-'));
  let host: Awaited<ReturnType<typeof launch>> | undefined;
  let provider: Awaited<ReturnType<typeof writeProvider>> | undefined;
  try {
    const ws = join(root, 'work');
    const { profile, git } = await prepare(root, ws);
    const file = join(ws, 'format.md');
    const index = (await git(['ls-files', '--stage'])).stdout;
    let write = false;
    provider = await writeProvider({
      path: 'format.md',
      text: 'PDF',
      finalText: reply,
      planAction(_request, action) {
        if (write) {
          write = false;
          return action;
        }
        return { tool: null, arguments: {} };
      },
    });
    host = await launch(root, { AURA_GIT_TEST_PROFILE: profile });
    const { app, page } = host;
    const errors: string[] = [];
    page.on('pageerror', (err) => errors.push(err.message));
    page.on('console', (msg) => {
      if (['warning', 'error'].includes(msg.type())) errors.push(msg.text());
    });
    const capture = async (name: string) => {
      const bytes = await app.evaluate(async ({ BrowserWindow }) =>
        (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
      );
      await writeFile(info.outputPath(name + '.png'), Buffer.from(bytes));
    };
    await stubMainClipboard(app);
    await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(1280, 920),
    );
    const setup = await armReadOnlyWrite(page, ws, provider.url, {
      title: '消息编辑测试',
      text: first,
    });
    expect(setup.error).toBeUndefined();
    const source = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await completed(page, source, 1);
    await changeMode(page, source, 'workspace_read_write');
    const submit = async (text: string) =>
      page.evaluate(
        async ({ session_id, text }) =>
          (
            await window.aura.v1.submitAgentMessage({
              session_id,
              text,
              destination: { lane: 'next_turn' },
            })
          ).ok,
        { session_id: source, text },
      );
    write = true;
    expect(await submit(question)).toBe(true);
    await completed(page, source, 2);
    expect(await readFile(file, 'utf8')).toBe('PDF');
    await writeFile(file, 'manual change\n');
    expect(await submit(later)).toBe(true);
    await completed(page, source, 3);
    const column = page.locator('.agent-conversation');
    const turns = column.locator('.agent-turn');
    const turn = turns.nth(1);
    const composer = page.locator('.composer textarea').first();
    await expect(turns).toHaveCount(3);
    await expect(turn).toContainText(question);
    await expect(turn).toContainText(reply);
    await expect(page).toHaveTitle('Aura');
    expect(page.url()).toMatch(/^aura:\/\/app\//u);
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    await composer.fill(draft);
    const user = turn.locator('.agent-user-message').first();
    const pencil = user.getByRole('button', { name: '编辑消息' });
    const copy = user.getByRole('button', { name: '复制消息' });
    await expect(pencil).toBeVisible();
    const box = await user.boundingBox(),
      a = await pencil.boundingBox(),
      b = await copy.boundingBox();
    expect(a!.y).toBeGreaterThanOrEqual(box!.y + box!.height);
    expect(Math.abs(a!.y - b!.y)).toBeLessThan(1);
    expect(a!.x + a!.width).toBeLessThanOrEqual(box!.x + box!.width + 1);
    await proximity(page, turn.locator('.agent-turn-footer .agent-reply-action'));
    await proximity(page, user.locator('.agent-reply-action'));
    await copy.click();
    await expect.poll(() => copiedThroughMain(app)).toContain(question);
    const xy = await position(copy);
    await page.mouse.move(xy.x - 150, xy.y);
    await expect.poll(() => opacity(copy)).toBeLessThan(0.55);
    await page.mouse.click(xy.x - 150, xy.y);
    await pencil.hover();
    await expect.poll(() => opacity(copy)).toBe(1);
    await capture('actions');
    const cadence = await page.evaluate(async () => {
      const target = document.querySelectorAll('.agent-user-actions button')[2]!;
      const b = target.getBoundingClientRect();
      const samples: number[] = [];
      const paint = () => new Promise<number>((done) => requestAnimationFrame(done));
      let last = await paint();
      for (let i = 0; i < 48; i++) {
        target.dispatchEvent(
          new PointerEvent('pointermove', {
            bubbles: true,
            pointerType: 'mouse',
            clientX: b.left - 120 * Math.sin(i / 15) ** 2,
            clientY: b.top + 5,
          }),
        );
        const next = await paint();
        samples.push(next - last);
        last = next;
      }
      samples.sort((a, b) => a - b);
      return {
        frames: samples.length,
        p50: samples[24],
        p95: samples[45],
        max: samples.at(-1),
        over50: samples.filter((dt) => dt > 50).length,
      };
    });
    console.log('action_frame_intervals_ms', JSON.stringify(cadence));
    const earlierRect = await turns.first().locator('.agent-user-message').boundingBox();
    await pencil.click();
    const form = turn.locator('form.message-editor');
    const input = form.getByRole('textbox');
    const send = form.getByRole('button', { name: '发送', exact: true });
    await expect(input).toHaveValue(question);
    await expect(input).toBeFocused();
    await expect(composer).toHaveValue(draft);
    await input.fill('临时内容');
    await form.getByRole('button', { name: '取消' }).click();
    await expect(pencil).toBeFocused();
    await expect(user).toContainText(question);
    await expect(page.locator('.session-row')).toHaveCount(1);
    await pencil.click();
    await expect(input).toHaveValue(question);
    await input.fill(replacement);
    await expect(send).toBeEnabled();
    await expect(turns.nth(2)).toContainText(later);
    const editor = await form.evaluate((node) => ({
      width: node.clientWidth,
      overflow: node.scrollWidth - node.clientWidth,
      animation: getComputedStyle(node).animationDuration,
      top: node.getBoundingClientRect().top,
    }));
    console.log('editor', JSON.stringify(editor));
    expect(editor.overflow).toBe(0);
    await form.evaluate(async (node) =>
      Promise.allSettled(node.getAnimations().map((a) => a.finished)),
    );
    const editedRect = await turns.first().locator('.agent-user-message').boundingBox();
    const delta = { x: editedRect!.x - earlierRect!.x, y: editedRect!.y - earlierRect!.y };
    console.log('earlier_message_shift', JSON.stringify(delta));
    expect.soft(Math.abs(delta.x)).toBeLessThanOrEqual(1);
    expect.soft(Math.abs(delta.y)).toBeLessThanOrEqual(1);
    await capture('editing');
    const start = provider.requests.length;
    await send.click();
    const menu = page.getByRole('menu', { name: '选择发送方式' });
    await expect(menu).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: '回退并发送' })).toBeVisible();
    await capture('send-choices');
    await menu.press('Escape');
    await expect(input).toHaveValue(replacement);
    await expect(column).toHaveAttribute('data-session-id', source);
    await send.click();
    await menu.getByRole('menuitem', { name: '在新分支发送' }).click();
    await expect(column).not.toHaveAttribute('data-session-id', source, { timeout: 20000 });
    await expect(page.getByRole('note', { name: '分支起点' })).toBeVisible({ timeout: 20000 });
    const branch = (await column.getAttribute('data-session-id'))!;
    await completed(page, branch, 2);
    const page2 = await history(page, branch);
    expect(page2.turns.map((row) => row.user_messages[0]?.text)).toEqual([first, replacement]);
    expect(page2.turns.map((row) => !!row.imported)).toEqual([true, false]);
    expect(page2.branch_origin?.before_user_event_id).toBe(
      (await history(page, source)).turns[1]?.turn.root_user_event_id,
    );
    const sent = JSON.stringify(provider.requests.slice(start).map((item) => item.messages));
    expect(sent).toContain(first);
    expect(sent).toContain('改为导出 SVG');
    expect(sent.includes(question) || sent.includes(later)).toBe(false);
    expect(provider.requests.length - start).toBe(1);
    await expect(composer).toHaveValue('');
    await expect(turns).toHaveCount(2);
    await expect(turns.last().locator('.agent-final-report')).toBeVisible();
    await capture('branch');
    await page.getByRole('button', { name: '打开原会话' }).click();
    await expect(column).toHaveAttribute('data-session-id', source);
    await expect(composer).toHaveValue(draft);
    await expect(turns).toHaveCount(3);
    await expect(turns.nth(2)).toContainText(later);
    await selectFixtureNight(root, app, page);
    await page.getByRole('button', { name: '返回会话', exact: true }).click();
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await app.evaluate(({ BrowserWindow }) => {
      const w = BrowserWindow.getAllWindows()[0]!;
      w.setContentSize(854, 590);
      w.webContents.setZoomFactor(1.25);
    });
    const editFirst = turns.first().getByRole('button', { name: '编辑消息' });
    await editFirst.click();
    const narrow = page.locator('.message-editor');
    const field = narrow.locator('textarea');
    await expect(field).toHaveValue(first);
    await field.fill('设计一个竖向的排版方案。\n'.repeat(66));
    await narrow.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
    const measures = await narrow.evaluate((node) => {
      const action = node.querySelector('.message-editor-send')!;
      const rect = action.getBoundingClientRect(),
        bounds = node.getBoundingClientRect();
      const s = getComputedStyle(action);
      const field = node.querySelector('textarea')!;
      return {
        width: innerWidth,
        height: innerHeight,
        overflow: node.scrollWidth - node.clientWidth,
        animation: getComputedStyle(node).animationDuration,
        ink: s.color,
        bg: s.backgroundColor,
        controls: rect.right <= bounds.right && rect.bottom <= bounds.bottom,
        clearance: document.querySelector('.composer')!.getBoundingClientRect().top - bounds.bottom,
        shadow: getComputedStyle(field).boxShadow,
        buttonHits: [rect.left + 2, rect.right - 2].every((x) =>
          action.contains(document.elementFromPoint(x, rect.bottom - 2)),
        ),
        obstructed: Array.from(document.querySelectorAll('.agent-follow')).some((button) => {
          if (!button.checkVisibility({ visibilityProperty: true })) return false;
          const r = button.getBoundingClientRect();
          return (
            r.left < bounds.right &&
            r.right > bounds.left &&
            r.bottom > bounds.top &&
            r.top < bounds.bottom
          );
        }),
        scrollable: field.scrollHeight > field.clientHeight,
      };
    });
    console.log('compact', JSON.stringify(measures));
    expect(measures.overflow).toBeLessThanOrEqual(1);
    expect(parseFloat(measures.animation)).toBeLessThan(0.01);
    expect(measures.controls && measures.scrollable).toBe(true);
    expect(contrast(measures.ink, measures.bg)).toBeGreaterThan(4.5);
    await expect(narrow.getByRole('button', { name: '发送' })).toBeInViewport();
    await capture('compact');
    expect.soft(measures.obstructed).toBe(false);
    expect.soft(measures.shadow).toBe('none');
    expect.soft(measures.buttonHits).toBe(true);
    expect.soft(measures.clearance).toBeGreaterThanOrEqual(6);
    await field.press('Escape');
    await expect(editFirst).toBeFocused();
    await editFirst.press('Enter');
    await expect(field).toHaveValue(first);
    await field.fill('另一个起点');
    await field.press('Enter');
    await expect(menu).toBeInViewport({ ratio: 0.99 });
    const [menuBox, sendBox] = await Promise.all([
      menu.boundingBox(),
      narrow.locator('.message-editor-send').boundingBox(),
    ]);
    expect(
      menuBox!.y + menuBox!.height <= sendBox!.y ||
        menuBox!.y >= sendBox!.y + sendBox!.height ||
        menuBox!.x + menuBox!.width <= sendBox!.x ||
        menuBox!.x >= sendBox!.x + sendBox!.width,
    ).toBe(true);
    await capture('compact-choices');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await expect(column).not.toHaveAttribute('data-session-id', source, { timeout: 20000 });
    await expect(page.getByRole('note', { name: '分支起点' })).toBeVisible({ timeout: 20000 });
    const fresh = (await column.getAttribute('data-session-id'))!;
    await completed(page, fresh, 1);
    expect((await history(page, fresh)).turns[0]?.user_messages[0]?.text).toBe('另一个起点');
    await page.getByRole('button', { name: '打开原会话' }).click();
    await expect(column).toHaveAttribute('data-session-id', source);
    expect((await history(page, source)).turns).toHaveLength(3);
    expect((await git(['ls-files', '--stage'])).stdout).toBe(index);
    expect(await readFile(file, 'utf8')).toBe('manual change\n');
    expect(provider.errors).toEqual([]);
    expect(errors).toEqual([]);
    await expect(page.locator('vite-error-overlay')).toHaveCount(0);
    console.log(
      'rewind',
      JSON.stringify({
        url: page.url(),
        title: await page.title(),
        sourceTurns: 3,
        middleBranch: 2,
        firstBranch: 1,
        errors,
        kept: true,
      }),
    );
  } finally {
    await host?.app.close();
    await provider?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 120 });
  }
});

// eslint-disable-next-line no-empty-pattern -- Electron uses its own isolated profile.
test('a stopped, paged original is editable in full and cancellation restores its position', async ({}, info) => {
  test.setTimeout(150000);
  const root = await mkdtemp(join(tmpdir(), 'aura-git-test-long-edit-'));
  let host: Awaited<ReturnType<typeof launch>> | undefined;
  let model: Awaited<ReturnType<typeof writeProvider>> | undefined;
  let release: (() => void) | undefined;
  try {
    const ws = join(root, 'work');
    const { profile } = await prepare(root, ws);
    model = await writeProvider({
      path: 'unused.md',
      text: 'unused',
      planAction: () => ({ tool: null, arguments: {} }),
    });
    host = await launch(root, { AURA_GIT_TEST_PROFILE: profile });
    const { app, page } = host;
    await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setContentSize(1180, 840),
    );
    const errors: string[] = [];
    page.on('pageerror', (e) => errors.push(e.message));
    page.on('console', (m) => {
      if (['error', 'warning'].includes(m.type())) errors.push(m.text());
    });
    const body =
      '请检查下列排版意见。\n' +
      '检查标题、表格及插图位置，保留旧稿供核对。\n'.repeat(1160) +
      '这是全文的最后一行。';
    expect(Buffer.byteLength(body)).toBeGreaterThan(65536);
    release = model.holdNext('正在检查。');
    const setup = await armReadOnlyWrite(page, ws, model.url, { title: '长消息测试', text: body });
    expect(setup.error).toBeUndefined();
    const source = setup.sessionId as string;
    await page.locator('.session-row').first().click();
    await expect.poll(() => model!.requests.length, { timeout: 30000 }).toBe(1);
    const firstTurn = page.locator('.agent-turn').first();
    const pencil = firstTurn.getByRole('button', { name: '编辑消息' });
    await expect(firstTurn.locator('.agent-user-message')).toBeAttached();
    await expect(pencil).toHaveCount(0);
    await page.getByRole('button', { name: '停止当前任务' }).click();
    await expect
      .poll(async () => (await history(page, source)).turns[0]?.turn.state.state, {
        timeout: 20000,
      })
      .toBe('cancelled');
    release();
    const initial = (await history(page, source)).turns[0]!.user_messages[0]!;
    expect(initial.total_bytes).toBe(Buffer.byteLength(body));
    expect(initial.text.length).toBeLessThan(body.length);
    const more = await page.evaluate(
      async (session_id) =>
        (
          await window.aura.v1.submitAgentMessage({
            session_id,
            text: '其他话题。',
            destination: { lane: 'next_turn' },
          })
        ).ok,
      source,
    );
    expect(more).toBe(true);
    await completed(page, source, 2);
    const actions = firstTurn.locator('.agent-turn-footer .agent-reply-action');
    await expect(actions).toHaveCount(2);
    await expect(actions.nth(0)).toHaveAccessibleName('继续');
    await expect(actions.nth(1)).toHaveAccessibleName('查看改动');
    await expect(firstTurn.locator('.agent-user-message')).toContainText('这是全文的最后一行。', {
      timeout: 20000,
    });
    await proximity(page, actions);
    await pencil.scrollIntoViewIfNeeded();
    const before = await position(pencil);
    const frame = await app.evaluate(async ({ BrowserWindow }) =>
      (await BrowserWindow.getAllWindows()[0]!.webContents.capturePage()).toPNG(),
    );
    await writeFile(info.outputPath('stopped.png'), Buffer.from(frame));
    await pencil.click();
    const input = firstTurn.locator('.message-editor textarea');
    await expect
      .poll(async () => (await input.inputValue()) === body, { timeout: 15000 })
      .toBe(true);
    await expect(input).toBeFocused();
    await expect(firstTurn.locator('.message-editor-send')).toBeInViewport();
    await input.press('Escape');
    await expect(pencil).toBeFocused();
    await expect(firstTurn.locator('.agent-user-message')).toContainText('这是全文的最后一行。');
    await expect.poll(async () => Math.abs((await position(pencil)).y - before.y)).toBeLessThan(2);
    const returned = await position(pencil);
    console.log(
      'paged_stopped',
      JSON.stringify({
        bytes: initial.total_bytes,
        previewBytes: Buffer.byteLength(initial.text),
        before,
        returned,
        errors,
      }),
    );
    await expect(page.locator('.session-row')).toHaveCount(1);
    await pencil.click();
    await expect.poll(async () => (await input.inputValue()) === body).toBe(true);
    await input.fill('仅核对插图。');
    const calls = model.requests.length;
    await input.press('Enter');
    await page.getByRole('menuitem', { name: '在新分支发送' }).click();
    const column = page.locator('.agent-conversation');
    // An empty projection between tabs has no id and is not yet the new conversation.
    await expect(column.getByRole('note', { name: '分支起点' })).toBeVisible({ timeout: 20000 });
    const branch = (await column.getAttribute('data-session-id'))!;
    expect(branch).not.toBe(source);
    await completed(page, branch, 1);
    expect((await history(page, branch)).turns[0]?.user_messages[0]?.text).toBe('仅核对插图。');
    expect(model.requests.length - calls).toBe(1);
    const words = JSON.stringify(model.requests.at(-1)!.messages);
    expect(words).toContain('仅核对插图。');
    expect(words.includes('这是全文的最后一行。') || words.includes('其他话题。')).toBe(false);
    expect((await history(page, source)).turns[0]?.turn.state.state).toBe('cancelled');
    expect(model.errors).toEqual([]);
    expect(errors).toEqual([]);
  } finally {
    release?.();
    await host?.app.close();
    await model?.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 120 });
  }
});
