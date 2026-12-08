// @vitest-environment node
import type { IpcErrorEnvelope } from '@aura/contracts/generated';
import { expect, test, vi } from 'vitest';
import { memoryBridge } from '../preload/memory.js';
const error = (code: string, message: string) =>
  ({ code, message, retryable: false }) as IpcErrorEnvelope;
const isError = (value: unknown): value is IpcErrorEnvelope =>
  typeof value === 'object' && value !== null && 'code' in value && 'message' in value;
test('Memory bridge refuses arbitrary roots and Core-only export commands and never replays', async () => {
  const send = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: { schema_version: 2, vaults: [] } })
    .mockRejectedValueOnce(new Error('local disconnect'))
    .mockResolvedValue({ ok: true, value: { schema_version: 2, vaults: [{}] } });
  const bridge = memoryBridge(send, error, isError);
  expect(Object.keys(bridge)).toEqual(['invoke']);
  expect((await bridge.invoke('memory.vaults.get', { workspace_id: null })).ok).toBe(true);
  expect(await bridge.invoke('memory.vaults.get', { root: 'C:/outside' } as never)).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_request' },
  });
  expect(await bridge.invoke('memory.export.chunk' as never, {} as never)).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_request' },
  });
  expect(send).toHaveBeenCalledTimes(1);
  expect(await bridge.invoke('memory.settings.get', {})).toMatchObject({
    ok: false,
    error: { code: 'memory.transport_failed' },
  });
  expect(send).toHaveBeenCalledTimes(2);
  expect(await bridge.invoke('memory.vaults.get', { workspace_id: null })).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_response' },
  });
});

test('memory settings accept omitted and boolean global recall settings and reject other types', async () => {
  const settings = { assist_recall: true };
  const updated = { ...settings, global_auto_recall: false };
  const invalid = { ...settings, global_auto_recall: 'false' };
  const send = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: { revision: 1, settings } })
    .mockResolvedValueOnce({ ok: true, value: { revision: 2, settings: updated } })
    .mockResolvedValueOnce({ ok: true, value: { revision: 2, settings: invalid } });
  const bridge = memoryBridge(send, error, isError);
  expect((await bridge.invoke('memory.settings.get', {})).ok).toBe(true);
  expect(
    (await bridge.invoke('memory.settings.update', { expected_revision: 1, settings: updated })).ok,
  ).toBe(true);
  expect(
    await bridge.invoke('memory.settings.update', {
      expected_revision: 2,
      settings: invalid,
    } as never),
  ).toMatchObject({ ok: false, error: { code: 'memory.invalid_request' } });
  expect(await bridge.invoke('memory.settings.get', {})).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_response' },
  });
  expect(send).toHaveBeenCalledTimes(3);
});

test('semantic settings and vector routes enforce their renderer contracts', async () => {
  const legacy = { assist_recall: true };
  const binding = { algorithm: 'sha256', hex: '34'.repeat(32) } as const;
  const selected = {
    ...legacy,
    semantic_mode: 'online' as const,
    semantic_online_model: {
      profile_id: 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAV',
      binding,
      dimensions: 384,
    },
  };
  const coverage = { total: 4, covered: 3, withheld: 1, pending: false, space_id: binding };
  const send = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: { revision: 1, settings: legacy } })
    .mockResolvedValueOnce({ ok: true, value: { revision: 2, settings: selected } })
    .mockResolvedValueOnce({ ok: true, value: coverage })
    .mockResolvedValueOnce({ ok: true, value: { ...coverage, covered: -1 } });
  const bridge = memoryBridge(send, error, isError);
  expect((await bridge.invoke('memory.settings.get', {})).ok).toBe(true);
  expect(
    (await bridge.invoke('memory.settings.update', { expected_revision: 1, settings: selected }))
      .ok,
  ).toBe(true);
  expect(
    await bridge.invoke('memory.settings.update', {
      expected_revision: 2,
      settings: { ...selected, semantic_mode: 'unknown' },
    } as never),
  ).toMatchObject({ ok: false, error: { code: 'memory.invalid_request' } });
  expect(
    await bridge.invoke('memory.semantic.local.install', {
      model_id: 'release-model',
      url: 'https://outside.invalid',
    } as never),
  ).toMatchObject({ ok: false, error: { code: 'memory.invalid_request' } });
  expect(await bridge.invoke('memory.vault.vectors.get', { scope: 'global' })).toEqual({
    ok: true,
    value: coverage,
  });
  expect(await bridge.invoke('memory.vault.vectors.rebuild', { scope: 'global' })).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_response' },
  });
  expect(send).toHaveBeenCalledTimes(4);
});

test('semantic retry takes no paths or provider details and validates the startup state', async () => {
  const status = {
    model_id: 'fixture',
    state: 'loading',
    has_installation: true,
    received_bytes: 99,
    total_bytes: 99,
  };
  const send = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: status })
    .mockResolvedValueOnce({ ok: true, value: { ...status, state: 'running' } })
    .mockResolvedValueOnce({ ok: true, value: { ...status, issue_file: 123 } });
  const bridge = memoryBridge(send, error, isError);
  expect(
    await bridge.invoke('memory.semantic.retry', { path: 'D:/outside' } as never),
  ).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_request' },
  });
  expect(await bridge.invoke('memory.semantic.retry', {})).toEqual({ ok: true, value: status });
  expect(await bridge.invoke('memory.semantic.retry', {})).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_response' },
  });
  expect(await bridge.invoke('memory.semantic.retry', {})).toMatchObject({
    ok: false,
    error: { code: 'memory.invalid_response' },
  });
  expect(send).toHaveBeenCalledTimes(3);
});

test('personal instruction and standing routes validate renderer inputs and Core output', async () => {
  const hash = { algorithm: 'blake3', hex: 'cd'.repeat(32) } as const;
  const view = {
    directory: 'D:/fixture/personal',
    can_edit: true,
    content: 'Use the jade tray.',
    hash,
  };
  const standing = {
    id: 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV',
    path: 'rules/rose.md',
    title: 'Rose',
    hash: hash.hex,
    status: 'active',
    enabled: true,
  };
  const warned = { ...standing, withheld_for_credentials: true };
  const send = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: view })
    .mockResolvedValueOnce({ ok: true, value: { ...view, can_edit: 'true' } })
    .mockResolvedValueOnce({ ok: true, value: { notes: [warned] } })
    .mockResolvedValueOnce({ ok: true, value: { completed: true, message: '已打开' } })
    .mockResolvedValueOnce({ ok: true, value: standing })
    .mockResolvedValueOnce({ ok: true, value: view })
    .mockResolvedValueOnce({
      ok: true,
      value: { notes: [{ ...warned, withheld_for_credentials: 'yes' }] },
    });
  const bridge = memoryBridge(send, error, isError);
  expect(await bridge.invoke('memory.instructions.get', {})).toEqual({ ok: true, value: view });
  expect(
    await bridge.invoke('memory.instructions.save', { content: '', expected_hash: hash }),
  ).toMatchObject({ ok: false, error: { code: 'memory.invalid_response' } });
  const invalid = { ok: false, error: { code: 'memory.invalid_request' } };
  expect(
    await bridge.invoke('memory.instructions.restore', { expected_hash: hash } as never),
  ).toMatchObject(invalid);
  expect(
    await bridge.invoke('memory.instructions.open_directory', { path: 'D:/other' } as never),
  ).toMatchObject(invalid);
  expect(
    await bridge.invoke('memory.vault.standing.set', {
      vault: { scope: 'global' },
      id: 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV',
      enabled: true,
      expected_hash: 12,
    } as never),
  ).toMatchObject(invalid);
  expect(await bridge.invoke('memory.vault.standing.list', { vault: { scope: 'global' } })).toEqual(
    { ok: true, value: { notes: [warned] } },
  );
  expect((await bridge.invoke('memory.instructions.open_directory', {})).ok).toBe(true);
  expect(
    (
      await bridge.invoke('memory.vault.standing.set', {
        vault: { scope: 'global' },
        id: 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV',
        enabled: true,
        expected_hash: hash.hex,
      })
    ).ok,
  ).toBe(true);
  expect(
    (
      await bridge.invoke('memory.instructions.restore', {
        expected_hash: hash,
        previous_hash: hash,
      })
    ).ok,
  ).toBe(true);
  expect(
    await bridge.invoke('memory.vault.standing.list', { vault: { scope: 'global' } }),
  ).toMatchObject({ ok: false, error: { code: 'memory.invalid_response' } });
  expect(send).toHaveBeenCalledTimes(7);
});
