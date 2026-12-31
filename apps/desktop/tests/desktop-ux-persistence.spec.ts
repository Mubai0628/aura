import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { finished, launch } from './s06/harness';
import { writeProvider } from './s06-file-write-provider.mjs';

function makeLongMessage(prefix: string, lines = 150): string {
  return Array.from(
    { length: lines },
    (_, index) => `${prefix} 第 ${index + 1} 行长文本内容用于测试自动折叠与平滑过渡效果。`,
  ).join('\n');
}

async function uiStateFile(root: string): Promise<string> {
  const found = (await readdir(root, { recursive: true })).filter((path) =>
    path.endsWith('ui-state.v1.json'),
  );
  expect(found.length).toBe(1);
  return join(root, found[0]!);
}

async function setupFixture(page: Page, wsA: string, wsB: string, providerUrl: string) {
  return page.evaluate(
    async ({ wsA, wsB, url }) => {
      const api = window.aura.v1;
      const createdA = await api.createWorkspace({ display_name: '工作区A', selected_root: wsA });
      if (!createdA.ok) throw new Error(JSON.stringify(createdA));
      const createdB = await api.createWorkspace({ display_name: '工作区B', selected_root: wsB });
      if (!createdB.ok) throw new Error(JSON.stringify(createdB));
      const wsAId = createdA.value.workspace.workspace_id;
      const wsBId = createdB.value.workspace.workspace_id;

      const session = await api.createSession({ workspace_id: wsAId, title: 'UX实测会话' });
      if (!session.ok) throw new Error(JSON.stringify(session));
      const sessionId = session.value.session_id;

      // Full access avoids approval prompts during scripted fs.list tool calls.
      const permBefore = await api.getSessionPermissionState({ session_id: sessionId });
      if (!permBefore.ok) throw new Error(JSON.stringify(permBefore));
      const permSet = await api.setSessionPermissionMode({
        session_id: sessionId,
        expected_revision: permBefore.value.revision,
        mode: 'full_access',
      });
      if (!permSet.ok) throw new Error(JSON.stringify(permSet));

      const settings = await api.getModelSettings();
      if (!settings.ok) throw new Error(JSON.stringify(settings));
      let revision = settings.value.models_revision;

      const addProvider = async (providerName: string, modelNames: string[]) => {
        const provider = await api.createModelProvider({
          expected_revision: revision,
          input: {
            display_name: providerName,
            source: { type: 'custom', catalog_provider_id: null },
          },
        });
        if (!provider.ok) throw new Error(JSON.stringify(provider));
        revision = provider.value.revision;

        const endpoint = await api.createModelEndpoint({
          expected_revision: revision,
          provider_id: provider.value.value.id,
          display_name: `${providerName} endpoint`,
          api_format: 'open_ai_chat_completions',
          base_url: url,
          discovery_mode: { type: 'disabled' },
          chat_output_token_field: 'max_tokens',
          chat_instruction_role: 'system',
          auth_scheme: 'none',
          openai_organization_id: null,
          openai_project_id: null,
          anthropic_workspace_id: null,
          timeouts: {
            connect_ms: 5000,
            first_event_ms: 10_000,
            stream_idle_ms: 10_000,
            total_ms: 60_000,
          },
          max_parallel_model_requests: 2,
        });
        if (!endpoint.ok) throw new Error(JSON.stringify(endpoint));
        revision = endpoint.value.revision;

        const profileIds: string[] = [];
        for (const modelName of modelNames) {
          const profile = await api.createModelProfile({
            expected_revision: revision,
            input: {
              endpoint_id: endpoint.value.value.id,
              provider_model_name: modelName.toLowerCase().replace(/\s+/g, '-'),
              display_name: modelName,
              notes: null,
              context_window_tokens: 256000,
            },
          });
          if (!profile.ok) throw new Error(JSON.stringify(profile));
          revision = profile.value.revision;

          const enabled = await api.updateModelProfile({
            expected_revision: revision,
            model_profile_id: profile.value.value.id,
            display_name: modelName,
            notes: null,
            enabled: true,
            request_defaults: {
              max_output_tokens: 4096,
              temperature: null,
              top_p: null,
              chat_output_token_field: null,
              chat_instruction_role: null,
            },
            historical_snapshot_max_tokens: 1024,
          });
          if (!enabled.ok) throw new Error(JSON.stringify(enabled));
          revision = enabled.value.revision;
          profileIds.push(profile.value.value.id);
        }
        return profileIds;
      };

      await addProvider('DeepSeekTest', ['DS Flash']);
      await addProvider('OpenCodeTest', ['OC Flash']);
      const tallIds = await addProvider(
        'OpenAITest',
        Array.from({ length: 12 }, (_, i) => `GPT-${String(i + 1).padStart(2, '0')}`),
      );

      const binding = await api.setSessionModelBinding({
        session_id: sessionId,
        expected_revision: '0',
        model_profile_id: tallIds[0]!,
      });
      if (!binding.ok) throw new Error(JSON.stringify(binding));

      return { wsAId, wsBId, sessionId };
    },
    { wsA, wsB, url: providerUrl },
  );
}

async function waitTurnCount(page: Page, sessionId: string, count: number) {
  await expect
    .poll(
      async () => {
        const res = await page.evaluate(
          (sid) => window.aura.v1.readAgentHistory({ session_id: sid, limit: 20 }),
          sessionId,
        );
        if (!res.ok) return -1;
        if (res.value.active) return -1;
        if (res.value.turns.at(-1)?.turn.state.state !== 'completed') return -1;
        return res.value.turns.length;
      },
      { timeout: 60_000 },
    )
    .toBeGreaterThanOrEqual(count);
  await finished(page, sessionId);
}

const launchUnthrottled = (dir: string) =>
  launch(dir, {}, undefined, [
    '--disable-backgrounding-occluded-windows',
    '--disable-renderer-backgrounding',
    '--disable-features=CalculateNativeWinOcclusion',
  ]);

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core in TEMP with local loopback model.
test('safe triangle, workspace persistence, two-tier turn/user-fold persistence, fold bar anchor, and collapsed long-message flight', async ({}, info) => {
  test.setTimeout(240_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-ux-e2e-'));
  const wsA = join(root, 'wsA');
  const wsB = join(root, 'wsB');
  await mkdir(wsA, { recursive: true });
  await mkdir(wsB, { recursive: true });
  await writeFile(join(wsA, 'notes.txt'), 'ux e2e fixture note\n', 'utf8');

  const model = await writeProvider({
    path: 'unused.md',
    text: '',
    finalText: '已完成本轮测试。',
    planAction: (requestFact) => {
      const messages = Array.isArray(requestFact?.messages)
        ? (requestFact.messages as Array<{ role?: string; content?: unknown }>)
        : [];
      const lastUser = [...messages]
        .reverse()
        .find(
          (m) =>
            m.role === 'user' &&
            typeof m.content === 'string' &&
            !m.content.includes('{"continuation"'),
        );
      const userText = typeof lastUser?.content === 'string' ? lastUser.content : '';
      if (requestFact?.step === 0 && userText.includes('长消息')) {
        return {
          tool: 'fs.read',
          arguments: { path: 'notes.txt', range: { range_kind: 'full' }, explicit_encoding: null },
        };
      }
      return { tool: null, arguments: {} };
    },
  });

  let current: Awaited<ReturnType<typeof launch>> | undefined;
  try {
    current = await launchUnthrottled(root);
    let { page } = current;
    await page.setViewportSize({ width: 1280, height: 760 });

    const { wsAId, wsBId, sessionId } = await setupFixture(page, wsA, wsB, model.url);

    // Open session UX实测会话 in 工作区A (guard if already expanded on fresh setup).
    const expandA = page.getByRole('button', { name: '展开 工作区A' });
    if (await expandA.isVisible()) await expandA.click();
    await page.getByRole('button', { name: 'UX实测会话', exact: true }).click();
    await expect(page.getByRole('textbox', { name: '输入消息' })).toBeVisible();

    // --- ITEM 2: Cascading ModelPicker safe triangle ---
    await page.getByRole('button', { name: /GPT-01/u }).click();
    const providerMenu = page.getByRole('group', { name: '提供商' });
    await expect(providerMenu).toBeVisible();
    const openaiRow = providerMenu.getByRole('menuitem', { name: /OpenAITest/u });
    const opencodeRow = providerMenu.getByRole('menuitem', { name: /OpenCodeTest/u });
    const deepseekRow = providerMenu.getByRole('menuitem', { name: /DeepSeekTest/u });
    await expect(page.getByRole('menu', { name: 'OpenAITest 的模型' })).toBeVisible();

    const oaBox = (await openaiRow.boundingBox())!;
    const ocBox = (await opencodeRow.boundingBox())!;
    const dsBox = (await deepseekRow.boundingBox())!;
    const submenuBox = (await page.locator('.model-submenu').boundingBox())!;

    // Start near right side of OpenAI, move diagonally toward the top-right corner of its tall submenu across OpenCodeTest & DeepSeek.
    const startX = oaBox.x + oaBox.width * 0.72;
    const startY = oaBox.y + oaBox.height * 0.5;
    await page.mouse.move(startX, startY);
    await page.mouse.move(oaBox.x + oaBox.width * 0.42, ocBox.y + ocBox.height * 0.5, { steps: 3 });
    await expect(page.getByRole('menu', { name: 'OpenAITest 的模型' })).toBeVisible();
    await page.mouse.move(oaBox.x + oaBox.width * 0.14, dsBox.y + dsBox.height * 0.7, { steps: 3 });
    await expect(page.getByRole('menu', { name: 'OpenAITest 的模型' })).toBeVisible();
    // Arrive inside submenu without switching away.
    await page.mouse.move(submenuBox.x + submenuBox.width * 0.7, submenuBox.y + 60, { steps: 2 });
    await page.waitForTimeout(320);
    await expect(page.getByRole('menu', { name: 'OpenAITest 的模型' })).toBeVisible();

    // Move back to OpenCodeTest vertically and verify it switches immediately.
    await page.mouse.move(ocBox.x + ocBox.width * 0.5, ocBox.y + ocBox.height * 0.5);
    await page.mouse.move(dsBox.x + dsBox.width * 0.5, dsBox.y + dsBox.height * 0.5);
    await expect(page.getByRole('menu', { name: 'DeepSeekTest 的模型' })).toBeVisible();
    await page.keyboard.press('Escape');

    // --- Send Turn 1 (long message + tool call) via UI ---
    const turn1Text = makeLongMessage('TURN1-长消息');
    const composer = page.getByRole('textbox', { name: '输入消息' });
    await composer.fill(turn1Text);
    await expect(page.getByRole('button', { name: '发送消息' })).toBeEnabled();

    // --- ITEM 5: Measure collapsed flight & zero blank frames on Turn 1 ---
    const flightFrames = await page.evaluate(
      () =>
        new Promise<
          Array<{
            at: number;
            hasGhost: boolean;
            ghostCollapsed: string | null;
            ghostHeight: number | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            hasVisibleUserBubble: boolean;
          }>
        >((resolve) => {
          const out: Array<{
            at: number;
            hasGhost: boolean;
            ghostCollapsed: string | null;
            ghostHeight: number | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            hasVisibleUserBubble: boolean;
          }> = [];
          const started = performance.now();
          const tick = () => {
            const ghost = document.querySelector<HTMLElement>('.agent-sending-flight');
            const bubbles = [
              ...document.querySelectorAll<HTMLElement>(
                '.agent-user-message:not(.agent-sending-flight)',
              ),
            ];
            const visibleBubble = bubbles.some((el) => {
              if (getComputedStyle(el).visibility === 'hidden') return false;
              const r = el.getBoundingClientRect();
              return r.height > 0 && r.bottom > 0 && r.top < window.innerHeight;
            });
            const ghostRect = ghost?.getBoundingClientRect();
            out.push({
              at: performance.now() - started,
              hasGhost: Boolean(ghost && getComputedStyle(ghost).visibility === 'visible'),
              ghostCollapsed: ghost?.getAttribute('data-collapsed') ?? null,
              ghostHeight: ghostRect?.height ?? null,
              ghostTop: ghostRect?.top ?? null,
              ghostBgOpacity: ghost ? getComputedStyle(ghost, '::before').opacity : null,
              hasVisibleUserBubble: visibleBubble,
            });
            if (performance.now() - started < 1200) requestAnimationFrame(tick);
            else resolve(out);
          };
          requestAnimationFrame(tick);
          document.querySelector<HTMLButtonElement>('button[aria-label="发送消息"]')!.click();
        }),
    );

    const seenGhost = flightFrames.filter((f) => f.hasGhost);
    expect(seenGhost.length).toBeGreaterThan(0);
    expect(seenGhost[0]!.ghostTop!).toBeGreaterThan(200);
    for (const frame of seenGhost) {
      expect(frame.ghostCollapsed).toBe('true');
      expect(frame.ghostHeight ?? 9999).toBeLessThan(520);
      expect(frame.ghostTop ?? -999).toBeGreaterThan(-120);
      expect(Number(frame.ghostBgOpacity ?? '0')).toBeGreaterThan(0.5);
    }
    for (let i = 1; i < seenGhost.length; i += 1) {
      expect(seenGhost[i]!.ghostTop!).toBeLessThanOrEqual(seenGhost[i - 1]!.ghostTop! + 2);
    }
    // Every frame after click must show either the ghost card or a landed visible bubble (zero blank frames).
    for (const frame of flightFrames.slice(2)) {
      expect(frame.hasGhost || frame.hasVisibleUserBubble).toBe(true);
    }
    await waitTurnCount(page, sessionId, 1);

    // --- Send Turn 2 (tall multi-line non-collapsed message; composer snaps instantly to >=240px) ---
    const turn2Text = Array.from(
      { length: 12 },
      (_, i) => `TURN2-多行消息第 ${i + 1} 行用于检验输入框瞬时展开与 GPU 零回拉`,
    ).join('\n');
    await composer.fill(turn2Text);
    const turn2Height = await composer.evaluate((el) => el.getBoundingClientRect().height);
    expect(turn2Height).toBeGreaterThanOrEqual(240);
    await expect(page.getByRole('button', { name: '发送消息' })).toBeEnabled();
    const turn2Before = await page.evaluate(() => {
      const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
      const prevTurn = [...document.querySelectorAll<HTMLElement>('.agent-turn')].at(-1);
      return {
        scrollTop: vp.scrollTop,
        maxScroll: vp.scrollHeight - vp.clientHeight,
        prevTurnBottom: prevTurn?.getBoundingClientRect().bottom ?? null,
      };
    });
    const shortFlightFrames = await page.evaluate(
      () =>
        new Promise<
          Array<{
            at: number;
            hasGhost: boolean;
            hasInbox: boolean;
            hasFollowBtn: boolean;
            scrollTop: number;
            maxScroll: number;
            prevTurnBottom: number | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            hasVisibleUserBubble: boolean;
            lastBubbleTop: number | null;
          }>
        >((resolve) => {
          const out: Array<{
            at: number;
            hasGhost: boolean;
            hasInbox: boolean;
            hasFollowBtn: boolean;
            scrollTop: number;
            maxScroll: number;
            prevTurnBottom: number | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            hasVisibleUserBubble: boolean;
            lastBubbleTop: number | null;
          }> = [];
          const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
          const prevTurn = [...document.querySelectorAll<HTMLElement>('.agent-turn')].at(-1);
          const started = performance.now();
          const tick = () => {
            const ghost = document.querySelector<HTMLElement>('.agent-sending-flight');
            const bubbles = [
              ...document.querySelectorAll<HTMLElement>(
                '.agent-user-message:not(.agent-sending-flight)',
              ),
            ];
            const visibleBubble = bubbles.some((el) => {
              if (getComputedStyle(el).visibility === 'hidden') return false;
              const r = el.getBoundingClientRect();
              return r.height > 0 && r.bottom > 0 && r.top < window.innerHeight;
            });
            const lastBubble = bubbles.at(-1);
            const lastBubbleVisible =
              lastBubble !== undefined && getComputedStyle(lastBubble).visibility !== 'hidden';
            const ghostRect = ghost?.getBoundingClientRect();
            out.push({
              at: performance.now() - started,
              hasGhost: Boolean(ghost && getComputedStyle(ghost).visibility === 'visible'),
              hasInbox: document.querySelector('.agent-inbox') !== null,
              hasFollowBtn: document.querySelector('.agent-follow') !== null,
              scrollTop: vp.scrollTop,
              maxScroll: vp.scrollHeight - vp.clientHeight,
              prevTurnBottom: prevTurn?.getBoundingClientRect().bottom ?? null,
              ghostTop: ghostRect?.top ?? null,
              ghostBgOpacity: ghost ? getComputedStyle(ghost, '::before').opacity : null,
              hasVisibleUserBubble: visibleBubble,
              lastBubbleTop:
                lastBubble && lastBubbleVisible ? lastBubble.getBoundingClientRect().top : null,
            });
            if (performance.now() - started < 1000) requestAnimationFrame(tick);
            else resolve(out);
          };
          requestAnimationFrame(tick);
          document.querySelector<HTMLButtonElement>('button[aria-label="发送消息"]')!.click();
        }),
    );
    expect(shortFlightFrames.every((f) => !f.hasInbox)).toBe(true);
    expect(shortFlightFrames.every((f) => !f.hasFollowBtn)).toBe(true);
    const seenShortGhost = shortFlightFrames.filter((f) => f.hasGhost);
    expect(seenShortGhost.length).toBeGreaterThan(0);
    for (const frame of seenShortGhost) {
      expect(Number(frame.ghostBgOpacity ?? '0')).toBeGreaterThan(0.5);
    }
    for (let i = 1; i < seenShortGhost.length; i += 1) {
      expect(seenShortGhost[i]!.ghostTop!).toBeLessThanOrEqual(
        seenShortGhost[i - 1]!.ghostTop! + 1.5,
      );
      if (
        seenShortGhost[i]!.prevTurnBottom !== null &&
        seenShortGhost[i - 1]!.prevTurnBottom !== null
      ) {
        expect(seenShortGhost[i]!.prevTurnBottom!).toBeLessThanOrEqual(
          seenShortGhost[i - 1]!.prevTurnBottom! + 1.5,
        );
      }
    }
    const shortMaxFrameGapMs = seenShortGhost.reduce(
      (worst, frame, idx) =>
        idx === 0 ? worst : Math.max(worst, frame.at - seenShortGhost[idx - 1]!.at),
      0,
    );
    console.log(`[Round-5 E2E] Turn 2 shortFlight maxFrameGapMs=${shortMaxFrameGapMs.toFixed(1)}`);
    expect(shortMaxFrameGapMs).toBeLessThan(120);
    if (seenShortGhost.at(-1)!.maxScroll > turn2Before.scrollTop + 60) {
      if (
        turn2Before.prevTurnBottom !== null &&
        seenShortGhost[0]!.prevTurnBottom !== null &&
        seenShortGhost.at(-1)!.prevTurnBottom !== null
      ) {
        expect(
          Math.abs(seenShortGhost[0]!.prevTurnBottom! - turn2Before.prevTurnBottom),
        ).toBeLessThan(50);
        expect(
          seenShortGhost[0]!.prevTurnBottom! - seenShortGhost.at(-1)!.prevTurnBottom!,
        ).toBeGreaterThan(40);
      }
    }
    const lastShortGhostIdx = shortFlightFrames.findLastIndex((f) => f.hasGhost);
    const firstShortLanded = shortFlightFrames
      .slice(lastShortGhostIdx + 1)
      .find((f) => f.lastBubbleTop !== null);
    if (firstShortLanded) {
      expect(
        Math.abs(firstShortLanded.lastBubbleTop! - seenShortGhost.at(-1)!.ghostTop!),
      ).toBeLessThanOrEqual(3);
    }
    for (const frame of shortFlightFrames.slice(2)) {
      expect(frame.hasGhost || frame.hasVisibleUserBubble).toBe(true);
    }
    await waitTurnCount(page, sessionId, 2);

    // --- Send Turn 3 (long collapsed message; composer snaps instantly to >=240px) ---
    const turn3Text = makeLongMessage('TURN3-长消息');
    await composer.fill(turn3Text);
    const turn3Height = await composer.evaluate((el) => el.getBoundingClientRect().height);
    expect(turn3Height).toBeGreaterThanOrEqual(240);
    await expect(page.getByRole('button', { name: '发送消息' })).toBeEnabled();
    const turn3Before = await page.evaluate(() => {
      const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
      const prevTurn = [...document.querySelectorAll<HTMLElement>('.agent-turn')].at(-1);
      return {
        scrollTop: vp.scrollTop,
        maxScroll: vp.scrollHeight - vp.clientHeight,
        prevTurnBottom: prevTurn?.getBoundingClientRect().bottom ?? null,
      };
    });
    const longFlightFrames = await page.evaluate(
      () =>
        new Promise<
          Array<{
            at: number;
            hasGhost: boolean;
            hasInbox: boolean;
            hasFollowBtn: boolean;
            scrollTop: number;
            maxScroll: number;
            prevTurnBottom: number | null;
            ghostCollapsed: string | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            lastBubbleTop: number | null;
          }>
        >((resolve) => {
          const out: Array<{
            at: number;
            hasGhost: boolean;
            hasInbox: boolean;
            hasFollowBtn: boolean;
            scrollTop: number;
            maxScroll: number;
            prevTurnBottom: number | null;
            ghostCollapsed: string | null;
            ghostTop: number | null;
            ghostBgOpacity: string | null;
            lastBubbleTop: number | null;
          }> = [];
          const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
          const prevTurn = [...document.querySelectorAll<HTMLElement>('.agent-turn')].at(-1);
          const started = performance.now();
          const tick = () => {
            const ghost = document.querySelector<HTMLElement>('.agent-sending-flight');
            const bubbles = [
              ...document.querySelectorAll<HTMLElement>(
                '.agent-user-message:not(.agent-sending-flight)',
              ),
            ];
            const lastBubble = bubbles.at(-1);
            const lastBubbleVisible =
              lastBubble !== undefined && getComputedStyle(lastBubble).visibility !== 'hidden';
            const ghostRect = ghost?.getBoundingClientRect();
            out.push({
              at: performance.now() - started,
              hasGhost: Boolean(ghost && getComputedStyle(ghost).visibility === 'visible'),
              hasInbox: document.querySelector('.agent-inbox') !== null,
              hasFollowBtn: document.querySelector('.agent-follow') !== null,
              scrollTop: vp.scrollTop,
              maxScroll: vp.scrollHeight - vp.clientHeight,
              prevTurnBottom: prevTurn?.getBoundingClientRect().bottom ?? null,
              ghostCollapsed: ghost?.getAttribute('data-collapsed') ?? null,
              ghostTop: ghostRect?.top ?? null,
              ghostBgOpacity: ghost ? getComputedStyle(ghost, '::before').opacity : null,
              lastBubbleTop:
                lastBubble && lastBubbleVisible ? lastBubble.getBoundingClientRect().top : null,
            });
            if (performance.now() - started < 1000) requestAnimationFrame(tick);
            else resolve(out);
          };
          requestAnimationFrame(tick);
          document.querySelector<HTMLButtonElement>('button[aria-label="发送消息"]')!.click();
        }),
    );
    expect(longFlightFrames.every((f) => !f.hasInbox)).toBe(true);
    expect(longFlightFrames.every((f) => !f.hasFollowBtn)).toBe(true);
    const seenLongGhost = longFlightFrames.filter((f) => f.hasGhost);
    expect(seenLongGhost.length).toBeGreaterThan(0);
    for (const frame of seenLongGhost) {
      expect(frame.ghostCollapsed).toBe('true');
      expect(Number(frame.ghostBgOpacity ?? '0')).toBeGreaterThan(0.5);
    }
    for (let i = 1; i < seenLongGhost.length; i += 1) {
      expect(seenLongGhost[i]!.ghostTop!).toBeLessThanOrEqual(
        seenLongGhost[i - 1]!.ghostTop! + 1.5,
      );
      if (
        seenLongGhost[i]!.prevTurnBottom !== null &&
        seenLongGhost[i - 1]!.prevTurnBottom !== null
      ) {
        expect(seenLongGhost[i]!.prevTurnBottom!).toBeLessThanOrEqual(
          seenLongGhost[i - 1]!.prevTurnBottom! + 1.5,
        );
      }
    }
    const longMaxFrameGapMs = seenLongGhost.reduce(
      (worst, frame, idx) =>
        idx === 0 ? worst : Math.max(worst, frame.at - seenLongGhost[idx - 1]!.at),
      0,
    );
    console.log(`[Round-5 E2E] Turn 3 longFlight maxFrameGapMs=${longMaxFrameGapMs.toFixed(1)}`);
    expect(longMaxFrameGapMs).toBeLessThan(120);
    if (seenLongGhost.at(-1)!.maxScroll > turn3Before.scrollTop + 60) {
      if (
        turn3Before.prevTurnBottom !== null &&
        seenLongGhost[0]!.prevTurnBottom !== null &&
        seenLongGhost.at(-1)!.prevTurnBottom !== null
      ) {
        expect(
          Math.abs(seenLongGhost[0]!.prevTurnBottom! - turn3Before.prevTurnBottom),
        ).toBeLessThan(50);
        expect(
          seenLongGhost[0]!.prevTurnBottom! - seenLongGhost.at(-1)!.prevTurnBottom!,
        ).toBeGreaterThan(40);
      }
    }
    const lastLongGhostIdx = longFlightFrames.findLastIndex((f) => f.hasGhost);
    const firstLongLanded = longFlightFrames
      .slice(lastLongGhostIdx + 1)
      .find((f) => f.lastBubbleTop !== null);
    if (firstLongLanded) {
      expect(
        Math.abs(firstLongLanded.lastBubbleTop! - seenLongGhost.at(-1)!.ghostTop!),
      ).toBeLessThanOrEqual(3);
    }
    await waitTurnCount(page, sessionId, 3);
    expect(model.errors).toEqual([]);

    // --- ISSUE 2: Floating scroll-to-bottom button must stay strictly below ModelPicker & submenu ---
    await page.setViewportSize({ width: 1024, height: 760 });
    await page.locator('.conversation-scroll').evaluate((el) => {
      el.scrollTop = 0;
    });
    const followBtn = page.getByRole('button', { name: '回到最新消息' });
    await expect(followBtn).toBeVisible();
    await page.getByRole('button', { name: /GPT-01/u }).click();
    await expect(page.getByRole('menu', { name: 'OpenAITest 的模型' })).toBeVisible();
    const zCheck = await page.evaluate(() => {
      const dock = document.querySelector<HTMLElement>('.conversation-dock')!;
      const followDock = document.querySelector<HTMLElement>('.agent-follow-dock')!;
      const follow = document.querySelector<HTMLElement>('.agent-follow')!;
      const submenu = document.querySelector<HTMLElement>('.model-submenu')!;
      const fRect = follow.getBoundingClientRect();
      const sRect = submenu.getBoundingClientRect();
      const ox1 = Math.max(fRect.left, sRect.left);
      const oy1 = Math.max(fRect.top, sRect.top);
      const ox2 = Math.min(fRect.right, sRect.right);
      const oy2 = Math.min(fRect.bottom, sRect.bottom);
      let overlapHitIsSubmenu = false;
      const hasOverlap = ox2 > ox1 && oy2 > oy1;
      if (hasOverlap) {
        const stack = document.elementsFromPoint((ox1 + ox2) / 2, (oy1 + oy2) / 2);
        const subIdx = stack.findIndex((el) => submenu.contains(el) || el === submenu);
        const followIdx = stack.findIndex((el) => follow.contains(el) || el === follow);
        overlapHitIsSubmenu = subIdx !== -1 && (followIdx === -1 || subIdx < followIdx);
      }
      return {
        dockZ: Number(getComputedStyle(dock).zIndex),
        followDockZ: Number(getComputedStyle(followDock).zIndex),
        hasOverlap,
        overlapHitIsSubmenu,
      };
    });
    expect(zCheck.dockZ).toBeGreaterThan(zCheck.followDockZ);
    if (zCheck.hasOverlap) {
      expect(zCheck.overlapHitIsSubmenu).toBe(true);
    }
    await page.keyboard.press('Escape');
    await page.setViewportSize({ width: 1280, height: 760 });

    // --- ITEM 4 & ISSUE 3: Non-sticky fold bar, expand scroll anchor (no jump to bottom), & collapse scroll anchor ---
    const turnEls = page.locator('.agent-turn');
    await expect(turnEls).toHaveCount(3);
    const turn3 = turnEls.nth(2);
    const turn1 = turnEls.nth(0);

    // ISSUE 3: Expand Turn 3 while its top slightly overlaps viewport top — scrollTop must stay put!
    const beforeExpandTop = await page.locator('.conversation-scroll').evaluate((el) => {
      const bubble = document
        .querySelectorAll('.agent-turn')[2]!
        .querySelector('.agent-user-message')!;
      const vpRect = el.getBoundingClientRect();
      const bRect = bubble.getBoundingClientRect();
      el.scrollTop = Math.max(0, el.scrollTop + (bRect.top - vpRect.top) + 32);
      el.dispatchEvent(new Event('scroll'));
      return el.scrollTop;
    });
    const turn3Expand = turn3.getByRole('button', { name: '展开全部' });
    await expect(turn3Expand).toBeVisible();
    await turn3Expand.click();
    await page.waitForTimeout(600);
    const afterExpandTop = await page
      .locator('.conversation-scroll')
      .evaluate((el) => el.scrollTop);
    expect(Math.abs(afterExpandTop - beforeExpandTop)).toBeLessThanOrEqual(2);
    const foldBar = turn3.locator('.agent-user-fold-bar');
    const foldPos = await foldBar.evaluate((el) => getComputedStyle(el).position);
    expect(foldPos).not.toBe('sticky');
    expect(foldPos).not.toBe('fixed');

    // Scroll to bottom of expanded Turn 3, click 收起内容, verify collapsed bubble stays inside viewport!
    await page.locator('.conversation-scroll').evaluate((el) => {
      el.scrollTop = el.scrollHeight;
    });
    await turn3.getByRole('button', { name: '收起内容' }).click();
    await page.waitForTimeout(550);
    const anchorCheck = await turn3.locator('.agent-user-message').evaluate((el) => {
      const vp = el.closest('.conversation-scroll')!.getBoundingClientRect();
      const rect = el.getBoundingClientRect();
      return {
        vpTop: vp.top,
        vpBottom: vp.bottom,
        top: rect.top,
        bottom: rect.bottom,
      };
    });
    expect(anchorCheck.bottom).toBeGreaterThan(anchorCheck.vpTop + 40);
    expect(anchorCheck.top).toBeLessThan(anchorCheck.vpBottom - 40);

    // Re-expand Turn 3 long user message AND Turn 3 process for persistence test!
    await turn3.getByRole('button', { name: '展开全部' }).click();
    const turn3Process = turn3.locator('.agent-turn-toggle');
    await expect(turn3Process).toHaveAttribute('aria-expanded', 'false');
    await turn3Process.click();
    await expect(turn3Process).toHaveAttribute('aria-expanded', 'true');

    // --- ITEM 3A: Turn 1 (dynamically loaded older history) defaults to collapsed; temp-persisted across Settings switch ---
    await page.locator('.conversation-scroll').evaluate((el) => {
      el.scrollTop = 0;
    });
    await expect(turn1.getByRole('button', { name: '展开全部' })).toBeVisible();
    const turn1Process = turn1.locator('.agent-turn-toggle');
    await expect(turn1Process).toHaveAttribute('aria-expanded', 'false');
    await turn1.getByRole('button', { name: '展开全部' }).click();
    await turn1Process.click();
    await expect(turn1Process).toHaveAttribute('aria-expanded', 'true');

    // Switch to Settings and back (same run, no exit): BOTH Turn 1 and Turn 3 stay expanded!
    await page.getByRole('button', { name: '设置', exact: true }).click();
    await page.getByRole('button', { name: '返回会话' }).click();
    await expect(
      page.locator('.agent-turn').nth(2).getByRole('button', { name: '收起内容' }),
    ).toBeVisible();
    await expect(page.locator('.agent-turn').nth(2).locator('.agent-turn-toggle')).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    await page.locator('.conversation-scroll').evaluate((el) => {
      el.scrollTop = 0;
    });
    await expect(
      page.locator('.agent-turn').nth(0).getByRole('button', { name: '收起内容' }),
    ).toBeVisible();
    await expect(page.locator('.agent-turn').nth(0).locator('.agent-turn-toggle')).toHaveAttribute(
      'aria-expanded',
      'true',
    );

    // --- ITEM 3B: Collapse 工作区A, expand 工作区B, verify ui-state.v1.json ---
    await page.getByRole('button', { name: '收起 工作区A' }).click();
    await page.getByRole('button', { name: '展开 工作区B' }).click();
    await expect
      .poll(async () => {
        const path = await uiStateFile(root);
        const raw = JSON.parse(await readFile(path, 'utf8')) as {
          expandedWorkspaces: string[] | null;
        };
        return raw.expandedWorkspaces;
      })
      .toEqual([wsBId]);

    // Capture screenshot before restart for evidence.
    await page.screenshot({ path: info.outputPath('before-restart.png') });

    // --- Restart Electron + Core ---
    await current.app.close();
    current = undefined;
    current = await launchUnthrottled(root);
    page = current.page;
    await page.setViewportSize({ width: 1280, height: 760 });

    // ITEM 3B after restart: 工作区A stays collapsed even though its session is restored, 工作区B stays expanded!
    await expect(page.getByRole('button', { name: '展开 工作区A' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    await expect(page.getByRole('button', { name: '收起 工作区B' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    expect(wsAId).not.toBe(wsBId);

    // ITEM 3A after restart: Wait for HistorySentinel/hydration (Turn 1 may auto-load on mount when Turn 2+3 start compact).
    const reloadedTurns = page.locator('.agent-turn');
    await expect
      .poll(async () => reloadedTurns.count(), { timeout: 15_000 })
      .toBeGreaterThanOrEqual(2);
    if ((await reloadedTurns.count()) < 3) {
      await page.locator('.conversation-scroll').evaluate((el) => {
        el.scrollTop = 0;
      });
      await expect(reloadedTurns).toHaveCount(3, { timeout: 15_000 });
    }
    const reloadedTurn3 = reloadedTurns.nth(2);
    const reloadedTurn1 = reloadedTurns.nth(0);

    // Recent Turn 3 remains expanded (disk persisted)!
    await expect(reloadedTurn3.getByRole('button', { name: '收起内容' })).toBeVisible();
    await expect(reloadedTurn3.locator('.agent-turn-toggle')).toHaveAttribute(
      'aria-expanded',
      'true',
    );

    // Older Turn 1 resets to collapsed (NOT disk persisted)!
    await page.locator('.conversation-scroll').evaluate((el) => {
      el.scrollTop = 0;
    });
    await expect(reloadedTurn1.getByRole('button', { name: '展开全部' })).toBeVisible();
    await expect(reloadedTurn1.locator('.agent-turn-toggle')).toHaveAttribute(
      'aria-expanded',
      'false',
    );

    await page.screenshot({ path: info.outputPath('after-restart.png') });
  } finally {
    await current?.app.close().catch(() => undefined);
    await model.close();
    await rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
});
