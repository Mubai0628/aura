import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { GraphLink, GraphNode } from '@aura/contracts/generated';
import { finished, launch } from './s06/harness';
import { writeProvider } from './s06-file-write-provider.mjs';

const launchUnthrottled = (dir: string, extraEnv: Record<string, string> = {}) =>
  launch(dir, extraEnv, undefined, [
    '--disable-backgrounding-occluded-windows',
    '--disable-renderer-backgrounding',
    '--disable-features=CalculateNativeWinOcclusion',
  ]);

function makeMarkdownPayload(label: string, targetBytes: number): string {
  const header = `# ${label}\n\n这是用于验证 **Markdown 一致性** 与长消息折叠的测试内容。\n\n`;
  const line = `- **条目**：${label} 的详细上下文说明，包含 \`src/e2e_canvas_probe.rs\` 引用。\n`;
  const lines: string[] = [header];
  let total = Buffer.byteLength(header, 'utf8');
  let i = 1;
  while (total < targetBytes) {
    const next = `${i}. ${line}`;
    lines.push(next);
    total += Buffer.byteLength(next, 'utf8');
    i += 1;
  }
  return lines.join('');
}

async function waitTurnCount(page: Page, sessionId: string, count: number) {
  await expect
    .poll(
      async () =>
        page.evaluate(async (sid) => {
          const head = await window.aura.v1.readAgentHistory({ session_id: sid, limit: 2 });
          if (!head.ok || head.value.active) return -1;
          if (head.value.turns.at(-1)?.turn.state.state !== 'completed') return -1;
          let total = head.value.turns.length;
          let cursor = head.value.next_before_turn_task_id;
          while (cursor) {
            const pageRes = await window.aura.v1.readAgentHistory({
              session_id: sid,
              before_turn_task_id: cursor,
              limit: 10,
            });
            if (!pageRes.ok) return -1;
            total += pageRes.value.turns.length;
            const nextCursor = pageRes.value.next_before_turn_task_id;
            if (!nextCursor || nextCursor === cursor || pageRes.value.turns.length === 0) break;
            cursor = nextCursor;
          }
          return total;
        }, sessionId),
      { timeout: 60_000 },
    )
    .toBeGreaterThanOrEqual(count);
  await finished(page, sessionId);
}

async function setupWorkspaceAndSessions(page: Page, wsRoot: string, providerUrl: string) {
  return page.evaluate(
    async ({ wsRoot, url }) => {
      const api = window.aura.v1;
      const ws = await api.createWorkspace({ display_name: '性能工作区', selected_root: wsRoot });
      if (!ws.ok) throw new Error(JSON.stringify(ws));
      const workspaceId = ws.value.workspace.workspace_id;

      const sLong = await api.createSession({ workspace_id: workspaceId, title: '长会话实测' });
      if (!sLong.ok) throw new Error(JSON.stringify(sLong));
      const sOther = await api.createSession({ workspace_id: workspaceId, title: '切换会话' });
      if (!sOther.ok) throw new Error(JSON.stringify(sOther));

      const longId = sLong.value.session_id;
      const otherId = sOther.value.session_id;
      const perm = await api.getSessionPermissionState({ session_id: longId });
      if (!perm.ok) throw new Error(JSON.stringify(perm));
      const mode = await api.setSessionPermissionMode({
        session_id: longId,
        expected_revision: perm.value.revision,
        mode: 'full_access',
      });
      if (!mode.ok) throw new Error(JSON.stringify(mode));

      const settings = await api.getModelSettings();
      if (!settings.ok) throw new Error(JSON.stringify(settings));
      let revision = settings.value.models_revision;
      const provider = await api.createModelProvider({
        expected_revision: revision,
        input: {
          display_name: 'PerfProvider',
          source: { type: 'custom', catalog_provider_id: null },
        },
      });
      if (!provider.ok) throw new Error(JSON.stringify(provider));
      revision = provider.value.revision;

      const endpoint = await api.createModelEndpoint({
        expected_revision: revision,
        provider_id: provider.value.value.id,
        display_name: 'Perf endpoint',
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

      const profile = await api.createModelProfile({
        expected_revision: revision,
        input: {
          endpoint_id: endpoint.value.value.id,
          provider_model_name: 'perf-fixture',
          display_name: 'Perf Flash',
          notes: null,
          context_window_tokens: 256000,
        },
      });
      if (!profile.ok) throw new Error(JSON.stringify(profile));
      revision = profile.value.revision;

      const enabled = await api.updateModelProfile({
        expected_revision: revision,
        model_profile_id: profile.value.value.id,
        display_name: 'Perf Flash',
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

      const binding = await api.setSessionModelBinding({
        session_id: longId,
        expected_revision: '0',
        model_profile_id: profile.value.value.id,
      });
      if (!binding.ok) throw new Error(JSON.stringify(binding));
      return { workspaceId, longId, otherId };
    },
    { wsRoot, url: providerUrl },
  );
}

async function seedTurns(page: Page, sessionId: string, messages: string[]) {
  for (let i = 0; i < messages.length; i += 1) {
    const res = await page.evaluate(
      ({ sid, text }) =>
        window.aura.v1.submitAgentMessage({
          session_id: sid,
          destination: { lane: 'next_turn' },
          text,
        }),
      { sid: sessionId, text: messages[i]! },
    );
    expect(res.ok).toBe(true);
    await waitTurnCount(page, sessionId, i + 1);
  }
}

interface FlightFrame {
  at: number;
  hasGhost: boolean;
  ghostMarkdown: boolean;
  ghostTop: number | null;
  ghostBottom: number | null;
  ghostHeight: number | null;
  lastBubbleMarkdown: boolean;
  lastBubbleTop: number | null;
  lastBubbleBottom: number | null;
  lastBubbleHeight: number | null;
  lastBubbleText: string;
  prevTurnBottom: number | null;
  scrollTop: number;
  maxScroll: number;
}

async function captureFlightParity(page: Page, text: string) {
  const composer = page.getByRole('textbox', { name: '输入消息' });
  await composer.fill(text);
  await expect(page.getByRole('button', { name: '发送消息' })).toBeEnabled();
  return page.evaluate(
    () =>
      new Promise<{ beforePrevTurnBottom: number | null; frames: FlightFrame[] }>((resolve) => {
        const frames: FlightFrame[] = [];
        const start = performance.now();
        const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
        const prevTurn = [...document.querySelectorAll<HTMLElement>('.agent-turn')].at(-1) ?? null;
        const beforePrevTurnBottom = prevTurn ? prevTurn.getBoundingClientRect().bottom : null;
        const tick = () => {
          const ghost = document.querySelector<HTMLElement>('.agent-sending-flight');
          const bubbles = [...document.querySelectorAll<HTMLElement>('.agent-user-message')].filter(
            (el) => !el.classList.contains('agent-sending-flight'),
          );
          const last = bubbles.at(-1);
          const body = last?.querySelector<HTMLElement>('.agent-message-text, .markdown-body');
          const ghostRect = ghost?.getBoundingClientRect();
          const lastRect = last?.getBoundingClientRect();
          frames.push({
            at: performance.now() - start,
            hasGhost: ghost !== null,
            ghostMarkdown: ghost?.querySelector('.markdown-body') !== null,
            ghostTop: ghostRect?.top ?? null,
            ghostBottom: ghostRect?.bottom ?? null,
            ghostHeight: ghostRect?.height ?? null,
            lastBubbleMarkdown: last?.querySelector('.markdown-body') !== null,
            lastBubbleTop: lastRect?.top ?? null,
            lastBubbleBottom: lastRect?.bottom ?? null,
            lastBubbleHeight: lastRect?.height ?? null,
            lastBubbleText: body?.textContent ?? '',
            prevTurnBottom: prevTurn ? prevTurn.getBoundingClientRect().bottom : null,
            scrollTop: vp.scrollTop,
            maxScroll: Math.max(0, vp.scrollHeight - vp.clientHeight),
          });
          if (performance.now() - start < 1250) {
            requestAnimationFrame(tick);
          } else {
            resolve({ beforePrevTurnBottom, frames });
          }
        };
        requestAnimationFrame(tick);
        document.querySelector<HTMLButtonElement>('button[aria-label="发送消息"]')!.click();
      }),
  );
}

function assertSmoothFlightLanding(
  label: string,
  capture: { beforePrevTurnBottom: number | null; frames: FlightFrame[] },
  options: { checkTakeoff?: boolean } = {},
) {
  const { beforePrevTurnBottom, frames } = capture;
  const firstGhostIdx = frames.findIndex((f) => f.hasGhost && f.ghostTop !== null);
  let lastGhostIdx = -1;
  for (let i = frames.length - 1; i >= 0; i -= 1) {
    if (frames[i]!.hasGhost && frames[i]!.ghostTop !== null) {
      lastGhostIdx = i;
      break;
    }
  }
  expect(firstGhostIdx, `${label}: ghost should appear`).toBeGreaterThanOrEqual(0);
  expect(lastGhostIdx, `${label}: last ghost frame should exist`).toBeGreaterThanOrEqual(
    firstGhostIdx,
  );
  const firstLandedIdx = frames.findIndex(
    (f, idx) => idx > lastGhostIdx && !f.hasGhost && f.lastBubbleTop !== null,
  );
  expect(firstLandedIdx, `${label}: landed frame should exist`).toBeGreaterThan(lastGhostIdx);

  const lastGhost = frames[lastGhostIdx]!;
  const firstLanded = frames[firstLandedIdx]!;
  const handoffDelta = Math.abs(firstLanded.lastBubbleTop! - lastGhost.ghostTop!);
  const bottomHandoffDelta = Math.abs(firstLanded.lastBubbleBottom! - lastGhost.ghostBottom!);
  const heightHandoffDelta = Math.abs(firstLanded.lastBubbleHeight! - lastGhost.ghostHeight!);

  const postWindow = frames
    .slice(firstLandedIdx)
    .filter(
      (f) =>
        f.at - firstLanded.at <= 300 && f.lastBubbleTop !== null && f.lastBubbleBottom !== null,
    );
  let maxPostDelta = 0;
  let prevTop = firstLanded.lastBubbleTop!;
  for (const frame of postWindow) {
    maxPostDelta = Math.max(maxPostDelta, Math.abs(frame.lastBubbleTop! - prevTop));
    prevTop = frame.lastBubbleTop!;
  }
  const maxPostFromLanded = postWindow.reduce(
    (acc, f) => Math.max(acc, Math.abs(f.lastBubbleTop! - firstLanded.lastBubbleTop!)),
    0,
  );
  const maxPostBottomFromLanded = postWindow.reduce(
    (acc, f) => Math.max(acc, Math.abs(f.lastBubbleBottom! - firstLanded.lastBubbleBottom!)),
    0,
  );

  const firstGhost = frames[firstGhostIdx]!;
  const takeoffPrevDelta =
    beforePrevTurnBottom !== null && firstGhost.prevTurnBottom !== null
      ? Math.abs(firstGhost.prevTurnBottom - beforePrevTurnBottom)
      : 0;

  console.log(
    `[flight-metrics] ${label}: handoffDelta=${handoffDelta.toFixed(2)}px ` +
      `bottomHandoffDelta=${bottomHandoffDelta.toFixed(2)}px ` +
      `heightHandoffDelta=${heightHandoffDelta.toFixed(2)}px ` +
      `maxPostStep=${maxPostDelta.toFixed(2)}px maxPostFromLanded=${maxPostFromLanded.toFixed(2)}px ` +
      `maxPostBottomFromLanded=${maxPostBottomFromLanded.toFixed(2)}px ` +
      `takeoffPrevDelta=${takeoffPrevDelta.toFixed(2)}px ` +
      `postFrames=${postWindow.length} ` +
      `maxScrollDelta=${(postWindow.at(-1)?.maxScroll ?? firstLanded.maxScroll) - firstLanded.maxScroll}px`,
  );

  expect(handoffDelta, `${label}: handoff delta`).toBeLessThanOrEqual(3);
  expect(bottomHandoffDelta, `${label}: bottom handoff delta`).toBeLessThanOrEqual(3);
  expect(heightHandoffDelta, `${label}: height handoff delta`).toBeLessThanOrEqual(2);
  expect(maxPostFromLanded, `${label}: post-landing drift within 300ms`).toBeLessThanOrEqual(3);
  expect(
    maxPostBottomFromLanded,
    `${label}: post-landing bottom drift within 300ms`,
  ).toBeLessThanOrEqual(3);
  if (options.checkTakeoff) {
    expect(takeoffPrevDelta, `${label}: frame-1 prevTurnBottom jump`).toBeLessThan(50);
  }
}

function makeGlobalMemoryNote(id: string, title: string, line: string): string {
  return [
    '---',
    'schema_version: 1',
    `id: "${id}"`,
    'scope: "global"',
    'category: "facts"',
    'status: "active"',
    'confidence: 0.9',
    'importance: 3',
    'recall_weight: 1',
    'created_at: "2026-12-25T00:00:00Z"',
    'updated_at: "2026-12-25T00:00:00Z"',
    'last_confirmed_at: null',
    'source_sessions: []',
    'source_events: []',
    'tags: []',
    'related_ids: []',
    'supersedes_ids: []',
    'conflicts_with_ids: []',
    '---',
    `# ${title}`,
    line,
    '',
  ].join('\n');
}

async function pullCanvasSnapshot(page: Page) {
  return page.evaluate(async () => {
    const memory = window.aura.v1.memory;
    const opened = await memory.invoke('memory.canvas.open', { workspace_id: null });
    if (!opened.ok) throw new Error(opened.error.message);
    let through = '0';
    const nodes: GraphNode[] = [];
    const links: GraphLink[] = [];
    let pending = true;
    for (let attempt = 0; attempt < 200; attempt += 1) {
      const pull = await memory.invoke('memory.canvas.pull', {
        session: opened.value,
        acknowledge_through: through,
        base_graph_revision: null,
      });
      if (!pull.ok) throw new Error(pull.error.message);
      if (pull.value.resync) throw new Error(pull.value.resync);
      for (const envelope of pull.value.envelopes) {
        through = envelope.sequence;
        if (envelope.payload.kind === 'begin') {
          pending = envelope.payload.pending;
          nodes.length = 0;
          links.length = 0;
        }
        if (envelope.payload.kind === 'chunk') {
          for (const item of envelope.payload.items) {
            if (item.kind === 'put_node') nodes.push(item.node);
            if (item.kind === 'put_link') links.push(item.link);
          }
        }
        if (envelope.payload.kind === 'end') {
          return { nodes, links, pending };
        }
      }
      await new Promise((done) => setTimeout(done, 35));
    }
    throw new Error('canvas did not publish a snapshot');
  });
}

async function waitSettledCanvas(page: Page, minLinks: number) {
  let latest: Awaited<ReturnType<typeof pullCanvasSnapshot>> | undefined;
  await expect
    .poll(
      async () => {
        latest = await pullCanvasSnapshot(page);
        return {
          settled: !latest.pending && latest.nodes.length >= 2 && latest.links.length >= minLinks,
          pending: latest.pending,
          links: latest.links.length,
          nodes: latest.nodes.length,
        };
      },
      { timeout: 60_000 },
    )
    .toMatchObject({ settled: true });
  return latest!;
}

async function snapshotCanvasCacheFiles(
  root: string,
): Promise<Array<{ rel: string; bytes: Buffer; mtimeMs: number }>> {
  const files = await readdir(root, { recursive: true });
  const hits = files.filter((f) => f.endsWith('.canvas-v2.json')).sort();
  expect(hits.length).toBeGreaterThanOrEqual(2);
  const entries = [];
  for (const rel of hits) {
    const full = join(root, rel);
    entries.push({ rel, bytes: await readFile(full), mtimeMs: (await stat(full)).mtimeMs });
  }
  return entries;
}

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core in TEMP with local loopback model.
test('history windowing, scroll memory, pre-hydrated scroll, Markdown send flights, and memory canvas restart cache', async ({}) => {
  test.setTimeout(240_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-hist-perf-'));
  const wsRoot = join(root, 'workspace');
  const memRoot = join(root, 'global-memories');
  await mkdir(wsRoot, { recursive: true });
  await mkdir(memRoot, { recursive: true });

  // Seed global memory notes before launch using valid schema_version: 1 frontmatter.
  await writeFile(
    join(memRoot, 'probe-alpha.md'),
    makeGlobalMemoryNote(
      'mem_00000000000000000000000101',
      'Probe Alpha',
      'Uses `src/e2e_canvas_probe.rs` directly.',
    ),
    'utf8',
  );
  await writeFile(
    join(memRoot, 'probe-beta.md'),
    makeGlobalMemoryNote(
      'mem_00000000000000000000000102',
      'Probe Beta',
      'Tests `src/e2e_canvas_probe.rs` behavior.',
    ),
    'utf8',
  );

  const finalAnswer = makeMarkdownPayload('模型最终答复', 4000);
  const model = await writeProvider({
    path: 'unused.md',
    text: '',
    finalText: finalAnswer,
    planAction: () => ({ tool: null, arguments: {} }),
  });

  let current: Awaited<ReturnType<typeof launch>> | undefined;
  try {
    current = await launchUnthrottled(root);
    let { page } = current;
    await page.setViewportSize({ width: 1280, height: 760 });

    const { longId, otherId } = await setupWorkspaceAndSessions(page, wsRoot, model.url);

    // Switch to 切换会话 before seeding so 长会话实测 is genuinely cold-opened below.
    const expandBtn = page.getByRole('button', { name: '展开 性能工作区' });
    if (await expandBtn.isVisible()) await expandBtn.click();
    await page.locator('button.session-row', { hasText: '切换会话' }).click();
    await expect(page.locator('.agent-conversation')).toHaveAttribute('data-session-id', otherId);

    // Seed 20 turns mixing ~29KB, ~3.5KB, and short Markdown user messages with ~4KB final answers.
    const seedList = Array.from({ length: 20 }, (_, i) => {
      const idx = i + 1;
      if (idx % 4 === 1) return makeMarkdownPayload(`SEED-LONG-${idx}`, 29_000);
      if (idx % 4 === 2) return makeMarkdownPayload(`SEED-MED-${idx}`, 3_500);
      return `SEED-SHORT-${idx} **重点** 检查 \`src/e2e_canvas_probe.rs\`。`;
    });
    await seedTurns(page, longId, seedList);

    // Cold-open the seeded long session: initial read fetches limit 2 (never all 20 turns).
    await page.locator('button.session-row', { hasText: '长会话实测' }).click();
    await expect(page.getByRole('textbox', { name: '输入消息' })).toBeVisible();
    await expect(page.locator('.agent-turn').last()).toContainText('SEED-SHORT-20');
    const mountedInitial = await page.locator('.agent-turn').count();
    expect(mountedInitial).toBeGreaterThanOrEqual(2);
    expect(mountedInitial).toBeLessThanOrEqual(10);

    // --- 1. Test all 3 send-flight types for Markdown parity & smooth landing ---
    const shortCapture = await captureFlightParity(page, 'FLIGHT-SHORT **加粗** 消息');
    expect(shortCapture.frames.some((f) => f.hasGhost && f.ghostMarkdown)).toBe(true);
    expect(shortCapture.frames.every((f) => !f.lastBubbleText.includes('**加粗**'))).toBe(true);
    assertSmoothFlightLanding('short', shortCapture);
    await waitTurnCount(page, longId, 21);

    const medCapture = await captureFlightParity(page, makeMarkdownPayload('FLIGHT-MED', 3500));
    expect(medCapture.frames.some((f) => f.hasGhost && f.ghostMarkdown)).toBe(true);
    expect(medCapture.frames.every((f) => !f.lastBubbleText.includes('**条目**'))).toBe(true);
    assertSmoothFlightLanding('med-3.5KB', medCapture);
    await waitTurnCount(page, longId, 22);

    const longCapture = await captureFlightParity(page, makeMarkdownPayload('FLIGHT-LONG', 29_000));
    expect(longCapture.frames.some((f) => f.hasGhost && f.ghostMarkdown)).toBe(true);
    assertSmoothFlightLanding('long-29KB', longCapture, { checkTakeoff: true });
    await waitTurnCount(page, longId, 23);

    // --- 2. Fast upward history scroll loads pre-hydrated turns down to SEED-LONG-1 ---
    const scrollViewport = page.locator('.conversation-scroll');
    let lowestSawJump = 0;
    for (let step = 0; step < 30; step += 1) {
      const before = await scrollViewport.evaluate((el) => el.scrollTop);
      if (before <= 1) {
        const hasFirst = await page.locator('.agent-turn').first().textContent();
        if (hasFirst?.includes('SEED-LONG-1')) break;
      }
      await scrollViewport.evaluate((el) => {
        el.scrollTop = Math.max(0, el.scrollTop - 1600);
        el.dispatchEvent(new Event('scroll'));
      });
      await page.waitForTimeout(160);
      const after = await scrollViewport.evaluate((el) => el.scrollTop);
      // Pre-hydration & scroll anchor should prevent massive downward snaps when paging older turns.
      if (after - before > 500) lowestSawJump = Math.max(lowestSawJump, after - before);
    }
    await expect(page.locator('.agent-turn').first()).toContainText('SEED-LONG-1');
    expect(lowestSawJump).toBeLessThanOrEqual(500);

    // --- 3. In-session viewport memory & bidirectional windowed switch-back ---
    const midTurn = page.locator('.agent-turn').nth(9);
    const midTurnId = await midTurn.getAttribute('data-turn-id');
    expect(midTurnId).toBeTruthy();
    await midTurn.evaluate((el) => {
      const vp = document.querySelector<HTMLElement>('.conversation-scroll')!;
      vp.scrollTop += el.getBoundingClientRect().top - vp.getBoundingClientRect().top - 12;
      vp.dispatchEvent(new Event('scroll'));
    });
    await page.waitForTimeout(120);

    // Switch to other session and back within the same Aura run.
    await page.locator('button.session-row', { hasText: '切换会话' }).click();
    await expect(page.locator('.agent-conversation')).toHaveAttribute('data-session-id', otherId);
    await page.locator('button.session-row', { hasText: '长会话实测' }).click();
    await expect(page.locator('.agent-conversation')).toHaveAttribute('data-session-id', longId);

    const mountedAfterSwitch = await page.locator('.agent-turn').count();
    // Initial anchored slice is 9 turns (4 above + anchor + 4 below); allow one adjacent HistorySentinel step.
    expect(mountedAfterSwitch).toBeLessThanOrEqual(15);
    expect(mountedAfterSwitch).toBeLessThan(23);
    await expect(page.getByRole('button', { name: '回到最新消息' })).toBeVisible();
    const restoredMidVisible = await page
      .locator(`.agent-turn[data-turn-id="${midTurnId}"]`)
      .isVisible();
    expect(restoredMidVisible).toBe(true);

    // Scroll down to trigger bottom HistorySentinel (loadNewer), then jump to latest.
    await scrollViewport.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
      el.dispatchEvent(new Event('scroll'));
    });
    await page.waitForTimeout(250);
    await page.getByRole('button', { name: '回到最新消息' }).click();
    await expect(page.locator('.agent-turn').last()).toContainText('FLIGHT-LONG');

    // --- 4. Memory Canvas settled snapshot zero-rewrite across restart ---
    const firstCanvas = await waitSettledCanvas(page, 1);
    const cacheBefore = await snapshotCanvasCacheFiles(root);

    // --- 5. Restart Electron + Core in the same TEMP root ---
    await current.app.close();
    current = undefined;
    await new Promise((done) => setTimeout(done, 150));

    current = await launchUnthrottled(root);
    page = current.page;
    await page.setViewportSize({ width: 1280, height: 760 });

    // Reopening the long session after restart opens at the newest turn (not the old middle turn).
    const expandAgain = page.getByRole('button', { name: '展开 性能工作区' });
    if (await expandAgain.isVisible()) await expandAgain.click();
    await page.locator('button.session-row', { hasText: '长会话实测' }).click();
    await expect(page.locator('.agent-turn').last()).toContainText('FLIGHT-LONG');
    const mountedAfterRestart = await page.locator('.agent-turn').count();
    expect(mountedAfterRestart).toBeGreaterThanOrEqual(2);
    expect(mountedAfterRestart).toBeLessThanOrEqual(15);
    expect(mountedAfterRestart).toBeLessThan(23);
    await expect
      .poll(
        () =>
          page
            .locator('.conversation-scroll')
            .evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop),
        { timeout: 5_000 },
      )
      .toBeLessThanOrEqual(90);

    // Reopening the memory canvas on unchanged vaults does NOT rewrite any .canvas-v2.json.
    const secondCanvas = await waitSettledCanvas(page, firstCanvas.links.length);
    expect(secondCanvas.links.length).toBe(firstCanvas.links.length);
    await page.waitForTimeout(250);
    const cacheAfter = await snapshotCanvasCacheFiles(root);
    expect(cacheAfter.length).toBe(cacheBefore.length);
    for (let i = 0; i < cacheBefore.length; i += 1) {
      expect(cacheAfter[i]!.rel).toBe(cacheBefore[i]!.rel);
      expect(cacheAfter[i]!.bytes.equals(cacheBefore[i]!.bytes)).toBe(true);
      expect(cacheAfter[i]!.mtimeMs).toBe(cacheBefore[i]!.mtimeMs);
    }
  } finally {
    await current?.app.close().catch(() => undefined);
    await model.close().catch(() => undefined);
    await rm(root, { recursive: true, force: true }).catch(() => undefined);
  }
});
