import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { MemorySettingsSnapshot } from '@aura/contracts/generated';
import { MemorySettings } from './MemorySettings';

const binding = { algorithm: 'sha256', hex: 'a'.repeat(64) };
const profileId = 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAV';

function fixture(mode: 'off' | 'local' | 'online' = 'off') {
  let settings: MemorySettingsSnapshot = {
    revision: 1,
    issue: null,
    settings: { semantic_mode: mode },
  };
  let status = {
    model_id: null as string | null,
    state: 'not_installed',
    has_installation: false,
    received_bytes: 0,
    total_bytes: 0,
    issue: null as string | null,
    issue_file: undefined as string | undefined,
  };
  const coverage = {
    total: 10,
    covered: 7,
    withheld: 1,
    pending: true,
    space_id: null,
    failure: { code: 'memory.embedding_load_failed', at: '2026-11-29T13:00:00Z' },
  };
  const invoke = vi.fn(async (route: string, params: unknown) => {
    switch (route) {
      case 'memory.settings.get':
        return { ok: true, value: settings };
      case 'memory.settings.update':
        settings = {
          ...settings,
          revision: settings.revision! + 1,
          settings: (params as MemorySettingsSnapshot).settings,
        };
        return { ok: true, value: settings };
      case 'memory.vaults.get':
        return {
          ok: true,
          value: {
            vaults: [
              {
                scope: 'global',
                directory: 'C:/TEMP/semantic',
                exists: true,
                valid: 10,
                invalid: 0,
                rebuilding: false,
                watcher_error: null,
                schema_version: 2,
                recent_changes: [],
              },
            ],
            schema_version: 2,
          },
        };
      case 'memory.semantic.models':
        return {
          ok: true,
          value: {
            local: [
              {
                id: 'minilm-int8-vnni',
                title: 'Paraphrase Multilingual MiniLM L12 v2 (INT8)',
                bytes: 252688219,
                installed_bytes: 141697380,
                memory: { loaded_bytes: 425721856, peak_bytes: 513802240 },
                files: [
                  { name: 'model.onnx', license: 'Apache-2.0' },
                  { name: 'tokenizer.json', license: 'Apache-2.0' },
                  { name: 'onnxruntime.dll', license: 'MIT' },
                ],
              },
            ],
            online: [
              {
                profile_id: profileId,
                binding,
                model: 'fixture-embed',
                provider: '环回提供商',
                endpoint: 'http://127.0.0.1:4321/v1/embeddings',
                catalog_match: 'matched',
                calibrated_dimensions: [],
              },
            ],
          },
        };
      case 'memory.semantic.local.status':
      case 'memory.semantic.retry':
        return { ok: true, value: status };
      case 'memory.semantic.local.install':
        status = {
          ...status,
          model_id: 'minilm-int8-vnni',
          state: 'downloading',
          received_bytes: 126344109,
          total_bytes: 252688219,
        };
        return { ok: true, value: status };
      case 'memory.semantic.local.cancel':
        status = { ...status, state: 'cancelled' };
        return { ok: true, value: status };
      case 'memory.vault.vectors.get':
      case 'memory.vault.vectors.rebuild':
        return { ok: true, value: coverage };
      default:
        throw new Error(`Unexpected memory route ${route}`);
    }
  });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<MemorySettings coreReady />);
  return {
    invoke,
    setStatus: (next: typeof status) => {
      status = next;
    },
  };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

// The vector model settings live on the drawer page behind the gear.
const semantic = async () => {
  if (!screen.queryByRole('region', { name: '语义关联' })) {
    const gear = await screen.findByRole('button', { name: '记忆设置' });
    if (gear.getAttribute('aria-expanded') !== 'true') await userEvent.click(gear);
    await userEvent.click(await screen.findByRole('tab', { name: '向量' }));
  }
  return within(await screen.findByRole('region', { name: '语义关联' }));
};

test('changes semantic mode only after showing what will be recalculated', async () => {
  const { invoke } = fixture();
  const panel = await semantic();
  expect(panel.getByRole('radio', { name: '关闭' }).getAttribute('aria-checked')).toBe('true');
  expect(panel.getByRole('radio', { name: '在线' }).hasAttribute('disabled')).toBe(false);
  await userEvent.click(panel.getByRole('radio', { name: '本地' }));
  expect(panel.getByText('将重算向量')).toBeTruthy();
  expect(invoke.mock.calls.some(([route]) => route === 'memory.settings.update')).toBe(false);
  await userEvent.click(panel.getByRole('button', { name: '保存语义关联' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      'memory.settings.update',
      expect.objectContaining({
        expected_revision: 1,
        settings: expect.objectContaining({ semantic_mode: 'local' }),
      }),
    ),
  );
  await waitFor(() => expect(panel.queryByText('将重算向量')).toBeNull());
  await userEvent.click((await semantic()).getByRole('radio', { name: '关闭' }));
  expect(panel.getByText('改用字面检索')).toBeTruthy();
  await userEvent.click((await semantic()).getByRole('button', { name: '保存语义关联' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      'memory.settings.update',
      expect.objectContaining({
        expected_revision: 2,
        settings: expect.objectContaining({ semantic_mode: 'off' }),
      }),
    ),
  );
});

test('local installation lists files, download and installed sizes, memory, and can be cancelled', async () => {
  const { invoke } = fixture('local');
  const panel = await semantic();
  expect(await panel.findByTitle('Paraphrase Multilingual MiniLM L12 v2 (INT8)')).toBeTruthy();
  expect(panel.getByText('许可证 Apache-2.0 · MIT').title).toBe(
    'model.onnx、tokenizer.json：Apache-2.0\nonnxruntime.dll：MIT',
  );
  for (const text of ['241 MB', '135 MB', '406 MB', '490 MB'])
    expect(panel.getByText(text)).toBeTruthy();
  await userEvent.click(panel.getByRole('button', { name: '安装本地模型' }));
  expect((await panel.findByRole('progressbar')).getAttribute('aria-valuenow')).toBe('126344109');
  await userEvent.click(panel.getByRole('button', { name: '取消下载' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('memory.semantic.local.cancel', {}));
  expect(await panel.findByText('已取消')).toBeTruthy();
});

test('shows a worker failure and its effect, with a direct retry action', async () => {
  const { invoke, setStatus } = fixture('local');
  setStatus({
    model_id: 'minilm-int8-vnni',
    state: 'failed',
    has_installation: true,
    issue: 'memory.embedding_warmup_timeout',
    issue_file: undefined,
    total_bytes: 252688219,
    received_bytes: 252688219,
  });
  const panel = await semantic();
  expect(await panel.findByText(/预热超时.*字面检索.*立即重试/u)).toBeTruthy();
  await userEvent.click(panel.getByRole('button', { name: '立即重试' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('memory.semantic.retry', {}));
});

test('identifies the failed download and offers a retry', async () => {
  const { setStatus } = fixture('local');
  setStatus({
    model_id: 'minilm-int8-vnni',
    state: 'failed',
    has_installation: false,
    issue: 'memory.embedding_download_failed',
    issue_file: 'model.onnx',
    total_bytes: 252688219,
    received_bytes: 126344109,
  });
  const panel = await semantic();
  const alert = await panel.findByRole('alert');
  expect(alert.textContent).toMatch(/model\.onnx.*下载中断.*字面检索.*重试下载/u);
  expect(panel.getByRole('button', { name: '重试下载' })).toBeTruthy();
});

test('describes the retained installation when replacement fails verification', async () => {
  const { setStatus } = fixture('local');
  setStatus({
    model_id: 'minilm-int8-vnni',
    state: 'failed',
    has_installation: true,
    issue: 'memory.embedding_install_integrity',
    issue_file: 'onnxruntime.dll',
    total_bytes: 252688219,
    received_bytes: 252688219,
  });
  const panel = await semantic();
  expect((await panel.findByRole('alert')).textContent).toMatch(
    /onnxruntime\.dll.*完整性.*未替换已有文件.*重新安装/u,
  );
  expect(panel.getByRole('button', { name: '卸载本地模型' })).toBeTruthy();
  expect(panel.getByRole('button', { name: '重新安装本地模型' })).toBeTruthy();
});

test('online explains the configured recipient and consent, and accepts an uncalibrated model', async () => {
  const { invoke } = fixture();
  const panel = await semantic();
  await userEvent.click(panel.getByRole('radio', { name: '在线' }));
  await userEvent.selectOptions(
    await panel.findByRole('combobox', { name: '嵌入模型' }),
    profileId,
  );
  expect(panel.getByText('未标定，只用字面检索').title).toBe('目录已匹配');
  expect(panel.getByText(/笔记正文和查询文字会发给/u).textContent).toContain('环回提供商');
  expect(panel.getByText('http://127.0.0.1:4321/v1/embeddings')).toBeTruthy();
  await userEvent.type(panel.getByRole('spinbutton', { name: '向量维度' }), '384');
  await userEvent.click(panel.getByRole('button', { name: '保存语义关联' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      'memory.settings.update',
      expect.objectContaining({
        settings: expect.objectContaining({
          semantic_mode: 'online',
          semantic_online_model: { profile_id: profileId, binding, dimensions: 384 },
        }),
      }),
    ),
  );
});

test('reports per-Vault coverage and confirms the selected scope before rebuilding', async () => {
  const { invoke } = fixture('local');
  const panel = await semantic();
  const group = await panel.findByRole('group', { name: '全局记忆向量' });
  expect((await within(group).findByText('7/10')).title).toBe('待补算 2 条，暂缓 1 条');
  expect(within(group).getByText(/本地模型未能加载/u)).toBeTruthy();
  await userEvent.click(within(group).getByRole('button', { name: '重建向量' }));
  expect(panel.getByText('重建全局记忆 10 条向量，至少 1 秒？')).toBeTruthy();
  expect(invoke.mock.calls.some(([route]) => route === 'memory.vault.vectors.rebuild')).toBe(false);
  await userEvent.click(panel.getByRole('button', { name: '确认重建' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vault.vectors.rebuild', {
      scope: 'global',
      workspace_id: null,
    }),
  );
});
