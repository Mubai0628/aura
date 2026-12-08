import { expect, test, type Page } from '@playwright/test';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { MemoryDesktopSnapshot, NativeMemoryMutationResult } from '@aura/contracts/generated';
import { armReadOnlyWrite } from './s06/setup';
import { answer, changeMode, finished, launch, pending, submit, absent } from './s06/harness';
import {
  writeProvider,
  type ProviderAction,
  type ProviderRequest,
} from './s06-file-write-provider.mjs';
import { throughEntry } from './tool-entry';
import { expectSecureSurface } from './electron-shell/renderer-api';
function lastTool(request: ProviderRequest): Record<string, unknown> | undefined {
  const last = request.messages
    .filter((value) => (value as { role?: string }).role === 'tool')
    .at(-1) as { content: string } | undefined;
  return last ? (JSON.parse(last.content) as Record<string, unknown>) : undefined;
}
async function snapshot(page: Page, workspace_id: string): Promise<MemoryDesktopSnapshot> {
  return page.evaluate(async (workspace_id) => {
    const result = await window.aura.v1.memory.invoke('memory.vaults.get', { workspace_id });
    if (!result.ok) throw new Error(JSON.stringify(result.error));
    return result.value;
  }, workspace_id);
}
// eslint-disable-next-line no-empty-pattern -- real Electron/Core and TEMP files; scripted loopback model only.
test('L05 Memory asks in ReadOnly, deletes once, archives without consolidation, and manages Vaults from settings', async ({}, info) => {
  test.setTimeout(300_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-l05-memory-'));
  await info.attach('isolated-data-root', { body: root, contentType: 'text/plain' });
  const workspace = join(root, 'workspace');
  await mkdir(workspace);
  const phases = new Map<string, string>();
  let action: ProviderAction = {
    tool: 'memory.create',
    arguments: {
      scope: 'project',
      items: [
        {
          body: '# 项目构建约定\n使用本机临时夹具。',
          confidence: 1,
        },
      ],
    },
  };
  let receipt: NativeMemoryMutationResult | undefined;
  const model = await writeProvider({
    path: 'unused',
    text: '',
    planAction(request) {
      const phase = phases.get(request.turn);
      if (phase === 'called') {
        if (action.tool === 'memory.create')
          receipt = (
            lastTool(request)?.outcome as { payload?: { value: NativeMemoryMutationResult } }
          )?.payload?.value;
        return { tool: null, arguments: {} };
      }
      if (
        request.tools.some((tool) =>
          (tool as { function: { name: string } }).function.name.startsWith(
            `${action.tool!.replaceAll('.', '_')}__`,
          ),
        )
      ) {
        phases.set(request.turn, 'called');
        return action;
      }
      if (phase === 'searched') {
        const hits = (
          lastTool(request)?.outcome as {
            payload?: { value: { results: Array<{ canonical_name: string; tool_id: string }> } };
          }
        )?.payload?.value.results;
        const hit = hits?.find((hit) => hit.canonical_name === action.tool);
        if (!hit) throw new Error('Memory delete must be discoverable');
        phases.set(request.turn, 'loaded');
        return { tool: 'tools.load', arguments: { tool_ids: [hit.tool_id], replace: [] } };
      }
      if (phase === 'loaded') {
        phases.set(request.turn, 'called');
        return throughEntry(action);
      }
      phases.set(request.turn, 'searched');
      return { tool: 'tools.search', arguments: { query: action.tool, limit: 50, cursor: null } };
    },
  });
  const current = await launch(root);
  try {
    const { app, page } = current;
    await expectSecureSurface(page);
    const setup = await armReadOnlyWrite(page, workspace, model.url, {
      title: 'L05 Memory',
      text: '记下项目构建约定',
    });
    expect(setup.error).toBeUndefined();
    const session = setup.sessionId as string;
    const workspaceId = setup.workspaceId as string;
    const question = await pending(page, session);
    expect(question.operation.content.action_kind).toBe('memory.create');
    expect(question.approval.allowed_decisions).toContain('allow_once');
    expect(await absent(join(workspace, '.memories'))).toBe(true);
    await answer(page, session, 'allow_once');
    await finished(page, session);
    expect(
      await readFile(join(workspace, '.memories/experience/项目构建约定.md'), 'utf8'),
    ).toContain('项目构建约定');
    expect(model.maintenanceRequests).toHaveLength(0);
    expect(receipt?.entries[0]).toMatchObject({ state: 'applied', reference: 'n1' });
    await changeMode(page, session, 'workspace_read_write');
    action = {
      tool: 'fs.write',
      arguments: {
        path: 'result.txt',
        text: 'actual local work',
        expected: { expected_kind: 'absent' },
      },
    };
    await submit(page, session, '执行实际临时工作');
    await finished(page, session);
    expect(model.maintenanceRequests).toHaveLength(0);
    action = {
      tool: 'memory.delete',
      arguments: { scope: 'project', targets: [receipt!.entries[0]!.reference] },
    };
    await submit(page, session, '删除先前项目约定');
    const deletion = await pending(page, session);
    expect(deletion.operation.content.action_kind).toBe('memory.delete');
    expect(deletion.approval.allowed_decisions).toEqual(['allow_once', 'deny']);
    await answer(page, session, 'allow_once');
    await finished(page, session);
    expect(await absent(join(workspace, '.memories/experience/项目构建约定.md'))).toBe(true);
    await page.evaluate(async (session_id) => {
      const archived = await window.aura.v1.archiveSession({ session_id });
      if (!archived.ok) throw new Error(JSON.stringify(archived.error));
    }, session);
    expect(await snapshot(page, workspaceId)).not.toHaveProperty('recent_runs');
    expect(model.maintenanceRequests).toHaveLength(0);
    expect(await absent(join(workspace, '.memories/events/recent.md'))).toBe(true);
    await page.getByRole('button', { name: '设置', exact: true }).click();
    await page
      .locator('.settings-navigation')
      .getByRole('button', { name: '记忆', exact: true })
      .click();
    const memory = page.getByRole('region', { name: '记忆设置' });
    // The canvas opens on the global memories; the project's are one step in.
    await expect(memory.getByRole('region', { name: '全局记忆', exact: true })).toBeVisible();
    await memory.getByRole('button', { name: '列表', exact: true }).click();
    await memory.getByRole('list', { name: '记忆列表' }).getByRole('button').first().click();
    await memory.getByRole('button', { name: '进入项目记忆' }).click();
    const project = memory.getByRole('region', { name: '项目记忆', exact: true });
    await expect(project.getByRole('button', { name: workspace })).toBeVisible();
    const choose = async (action: string) => {
      await project.getByRole('button', { name: '更多', exact: true }).click();
      await page.getByRole('menuitem', { name: action, exact: true }).click();
    };
    // The memory settings sit in the drawer behind the gear.
    await memory.getByRole('button', { name: '记忆设置', exact: true }).click();
    const assist = memory.getByRole('switch', { name: '辅助召回' });
    await expect(assist).toBeChecked();
    await assist.uncheck();
    await expect(memory.getByRole('switch', { name: '任务完成后自动整理记忆' })).toHaveCount(0);
    // A switch saves as it is changed.
    await expect
      .poll(() =>
        page.evaluate(async () => {
          const result = await window.aura.v1.memory.invoke('memory.settings.get', {});
          if (!result.ok) throw new Error(JSON.stringify(result.error));
          return result.value.settings.assist_recall;
        }),
      )
      .toBe(false);
    await mkdir(join(workspace, '.memories/rules'), { recursive: true });
    await writeFile(join(workspace, '.memories/rules/bad.md'), '# invalid manual note\n');
    await choose('校验');
    const found = page.getByRole('dialog', { name: '校验结果' });
    await expect(found).toContainText('rules/bad.md');
    await found.getByRole('button', { name: '关闭', exact: true }).click();
    const before = await readFile(join(workspace, '.memories/rules/bad.md'), 'utf8');
    await choose('预览修复');
    const repair = page.getByRole('dialog', { name: '修复预览' });
    await expect(repair.getByRole('button', { name: '应用此预览' })).toBeVisible();
    await expect(repair).toContainText('按修复时间占位');
    expect(await readFile(join(workspace, '.memories/rules/bad.md'), 'utf8')).toBe(before);
    await repair.getByRole('button', { name: '应用此预览' }).click();
    await expect(memory).toContainText('修复已应用');
    await choose('重建索引');
    await expect(memory).toContainText('索引已从文件重建');
    await app.evaluate(
      ({ dialog, shell }, destination) => {
        Reflect.set(dialog, 'showSaveDialog', async () => ({
          canceled: false,
          filePath: destination,
        }));
        Reflect.set(shell, 'openPath', async () => '');
      },
      join(root, 'vault.zip'),
    );
    await project.getByRole('button', { name: /^打开目录/u }).click();
    await expect(project).toContainText(/已打开\s*Vault 目录/u);
    await choose('导出 ZIP');
    await expect(project).toContainText('Vault 已完整导出为 ZIP');
    expect((await readFile(join(root, 'vault.zip'))).readUInt32LE(0)).toBe(0x04034b50);
    expect(model.errors).toEqual([]);
    const screenshot = info.outputPath('memory-settings.png');
    await page.screenshot({ path: screenshot, fullPage: true });
    await info.attach('memory-settings-ui', { path: screenshot, contentType: 'image/png' });
    await info.attach('memory-desktop-final', {
      body: JSON.stringify(await snapshot(page, workspaceId), null, 2),
      contentType: 'application/json',
    });
  } finally {
    await current.app.close();
    await model.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
