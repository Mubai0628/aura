import { expect, test, type Page } from '@playwright/test';
import { createHash } from 'node:crypto';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import type { GraphNode, GraphPosition } from '@aura/contracts/generated';
import { launch } from './s06/harness';

const repo = resolve(import.meta.dirname, '../../..');

async function snapshot(page: Page) {
  return page.evaluate(async () => {
    const memory = window.aura.v1.memory;
    const opened = await memory.invoke('memory.canvas.open', { workspace_id: null });
    if (!opened.ok) throw new Error(opened.error.message);
    const nodes: GraphNode[] = [];
    const positions: { id: GraphNode['id']; position: GraphPosition }[] = [];
    let through = '0';
    let pending = true;
    for (let attempt = 0; attempt < 200; attempt++) {
      const pull = await memory.invoke('memory.canvas.pull', {
        session: opened.value,
        acknowledge_through: through,
        base_graph_revision: null,
      });
      if (!pull.ok) throw new Error(pull.error.message);
      if (pull.value.resync) throw new Error(pull.value.resync);
      for (const envelope of pull.value.envelopes) {
        through = envelope.sequence;
        if (envelope.payload.kind === 'begin') pending = envelope.payload.pending;
        if (envelope.payload.kind === 'chunk') {
          for (const item of envelope.payload.items) {
            if (item.kind === 'put_node') nodes.push(item.node);
            if (item.kind === 'position') positions.push(item);
          }
        }
        if (envelope.payload.kind === 'end') return { nodes, positions, pending };
      }
      await new Promise((done) => setTimeout(done, 35));
    }
    throw new Error('isolated canvas did not publish a snapshot');
  });
}

async function memoryPage(page: Page) {
  const nav = page.getByRole('navigation', { name: '设置分类' });
  if (!(await nav.isVisible()))
    await page.getByRole('button', { name: '设置', exact: true }).click();
  await nav.getByRole('button', { name: '记忆', exact: true }).click();
  const canvas = page.getByRole('application', { name: '记忆画布' });
  await expect(canvas).toBeVisible();
  await expect(page.locator('.memory-stage')).not.toHaveAttribute('aria-busy', 'true');
  return canvas;
}

// eslint-disable-next-line no-empty-pattern -- Isolated Electron/Core rather than a browser fixture.
test('dragging a project circle and a global note saves both at the next start', async ({}) => {
  test.setTimeout(120_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-pin-'));
  const workspace = join(root, 'fixture-project');
  const global = join(root, 'global-memories');
  let current;
  try {
    await mkdir(workspace);
    await mkdir(global);
    const seed = await readFile(
      join(repo, 'fixtures/memory/samples/project-a/facts/sunset.md'),
      'utf8',
    );
    await writeFile(
      join(global, 'folio.md'),
      seed
        .replace('scope: "project"', 'scope: "global"')
        .replace('status: "archived"', 'status: "active"')
        .replace(/\n# [\s\S]*/u, '\n# 画布回归抄本\n合成测试记忆。\n'),
    );
    const manifest = JSON.parse(
      await readFile(join(repo, 'target/aura-dev-runtime/component-manifest.json'), 'utf8'),
    ) as { bundle_namespace: string };
    const ns = createHash('sha256').update(manifest.bundle_namespace).digest('hex').slice(0, 32);
    const pinsFile = join(root, 'Local/Aura/namespaces', ns, 'data/memory-canvas-pins.v1.json');
    const saved = async () =>
      Object.values(
        JSON.parse(
          await readFile(pinsFile, 'utf8').catch((error: NodeJS.ErrnoException) => {
            if (error.code === 'ENOENT') return '{}';
            throw error;
          }),
        ) as Record<string, { x: number; y: number; pinned: boolean }>,
      ).filter((p) => p.pinned);
    current = await launch(root);
    // Wide enough for a memory to be shown in the middle with its details beside it.
    await current.app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0]!.setSize(1440, 980),
    );
    const { page } = current;
    const created = await page.evaluate(
      async (path) =>
        window.aura.v1.createWorkspace({
          selected_root: path,
          display_name: '画布回归项目',
        }),
      workspace,
    );
    expect(created).toMatchObject({
      ok: true,
      value: { workspace: { display_name: '画布回归项目' } },
    });
    let view: Awaited<ReturnType<typeof snapshot>> | undefined;
    await expect
      .poll(
        async () => {
          view = await snapshot(page);
          return { pending: view.pending, kinds: view.nodes.map((n) => n.id.kind).sort() };
        },
        { timeout: 15_000 },
      )
      .toEqual({ pending: false, kinds: ['global', 'workspace'] });
    const layout = view!;
    const canvas = await memoryPage(page);
    const center = () =>
      canvas.evaluate(async (element) => {
        await new Promise<void>((done) =>
          requestAnimationFrame(() => requestAnimationFrame(() => done())),
        );
        const box = element.getBoundingClientRect();
        return { x: box.left + box.width / 2, y: box.top + box.height / 2 };
      });
    const search = page.getByRole('searchbox', { name: '搜索记忆' });
    const targets = [
      ['workspace', '画布回归项目'],
      ['global', '画布回归抄本'],
    ] as const;
    for (const [stage, [kind, title]] of targets.entries()) {
      const position = layout.positions.find((item) => item.id.kind === kind)!;
      const previousPins = await saved();
      await search.fill(title);
      await expect(page.getByText('1 条', { exact: true })).toBeVisible();
      await search.press('Enter');
      await expect(page.getByRole('complementary', { name: /^(记忆详情|项目)$/u })).toBeVisible();
      await expect(page.locator('.memory-canvas-host[data-gliding]')).toHaveCount(0);
      const aimed = await center();
      const target = page.getByRole('menu');
      await page.mouse.click(aimed.x, aimed.y, { button: 'right' });
      await expect(target).toHaveAttribute('aria-label', title);
      await page.keyboard.press('Escape');
      await expect(target).toHaveCount(0);
      const { x, y } = await center();
      await page.mouse.move(x, y);
      await page.mouse.down();
      await page.mouse.move(x + 54, y + 40, { steps: 5 });
      await page.mouse.up();
      await expect
        .poll(async () => ({
          pinned: (await saved()).length,
          alerts: await page.locator('.memory-stage').getByRole('alert').allTextContents(),
        }))
        .toEqual({ pinned: stage + 1, alerts: [] });
      const stored = (await saved()).find(
        (at) => !previousPins.some((old) => old.x === at.x && old.y === at.y),
      );
      expect(stored).toBeDefined();
      expect(stored!.x).toBeGreaterThan(position.position.x);
      expect(stored!.y).toBeGreaterThan(position.position.y);
      position.position = { ...position.position, x: stored!.x, y: stored!.y, placed: true };
    }
    await current.app.close();
    const restarted = await launch(root);
    current = restarted;
    const placed = (positions: typeof layout.positions) =>
      positions
        .flatMap(({ id, position }) =>
          position.placed ? [{ kind: id.kind, x: position.x, y: position.y }] : [],
        )
        .sort((a, b) => a.kind.localeCompare(b.kind));
    await expect
      .poll(async () => placed((await snapshot(restarted.page)).positions))
      .toEqual(placed(layout.positions));
    await memoryPage(restarted.page);
  } finally {
    await current?.app.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
