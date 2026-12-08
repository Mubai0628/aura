import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { HttpCredentials } from './HttpCredentials';
import { resetScopedToolProjectionStoreForTests } from '../tool-projection-store';

afterEach(() => {
  cleanup();
  resetScopedToolProjectionStoreForTests();
});

const TOOL_ID = 'tol_01AAAAAAAAAAAAAAAAAAAAAAAA';
const definition = {
  payload: {
    versions: [
      {
        instances: [
          {
            credential_slot_binding: {
              bound_credential: {
                binding_revision: '2',
                credential_id: 'cred_A',
                credential_revision: '1',
              },
              placement: { placement: 'http_bearer_authorization' },
              rebind_required_reason: null,
              slot_key: 'api_key',
            },
            entity_revision: '3',
            tool_instance_id: 'tin_01AAAAAAAAAAAAAAAAAAAAAAAA',
          },
        ],
      },
    ],
  },
  projection_kind: 'tool_definition',
  projection_scope: { tool_id: TOOL_ID, type: 'tool_definition' },
  revision: '1',
  runtime_instance_id: 'run_01ARZ3NDEKTSV4RRFFQ69G5FAV',
};

const record = (credential_id: string, display_name: string) => ({
  credential_id,
  credential_revision: '1',
  display_name,
  row_revision: '1',
  state: 'configured',
});

const stub = (v1: Record<string, unknown>) =>
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        listToolCredentials: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            credentials: [record('cred_A', '搜索服务'), record('cred_B', '备用')],
            pending_credential_ids: [],
          },
        }),
        onToolProjection: vi.fn(() => vi.fn()),
        refreshToolProjection: vi.fn().mockResolvedValue({ ok: true, value: definition }),
        subscribeToolProjection: vi.fn().mockResolvedValue({ ok: true, value: undefined }),
        unsubscribeToolProjection: vi.fn().mockResolvedValue({ ok: true, value: undefined }),
        ...v1,
      },
    },
  });

test('a binding that cannot be subscribed says why and that it is retried', async () => {
  stub({
    refreshToolProjection: vi.fn().mockResolvedValue({
      ok: false,
      error: { code: 'tool_projection.unavailable', message: 'no committed value' },
    }),
    subscribeToolProjection: vi.fn().mockResolvedValue({
      ok: false,
      error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
    }),
  });
  render(<HttpCredentials toolId={TOOL_ID as never} onClose={vi.fn()} />);
  expect(
    await screen.findByText(
      '凭据还没有读到（Aura Core 没有及时回复），正在重试；一直这样请重启 Aura。',
    ),
  ).toBeTruthy();
  expect(screen.queryByText('正在读取凭据…')).toBeNull();
});

test('a switch that did not go off says http.request still uses the key', async () => {
  stub({
    clearToolInstanceCredential: vi.fn().mockResolvedValue({
      ok: false,
      error: { code: 'tools.failed', message: 'failed' },
    }),
  });
  render(<HttpCredentials toolId={TOOL_ID as never} onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole('switch', { name: '使用 搜索服务', checked: true }));
  expect(await screen.findByText('凭据没有停用，http.request 仍在使用它；请重试。')).toBeTruthy();
});

test('using a key binds exactly the one on screen, from what Core offers now', async () => {
  const bind = vi.fn().mockResolvedValue({ ok: true, value: null });
  const offered = (revision: string) => ({
    ok: true,
    value: {
      candidate_set_revision: '9',
      candidates: [{ credential_id: 'cred_B', credential_revision: revision }],
      credential_slot_key: 'api_key',
      instance_revision: '3',
      placement: { placement: 'http_bearer_authorization' },
      tool_instance_id: 'tin_01AAAAAAAAAAAAAAAAAAAAAAAA',
    },
  });
  stub({
    bindToolInstanceCredential: bind,
    getToolCredentialCandidates: vi
      .fn()
      .mockResolvedValueOnce(offered('2'))
      .mockResolvedValue(offered('1')),
  });
  render(<HttpCredentials toolId={TOOL_ID as never} onClose={vi.fn()} />);
  const other = () => screen.findByRole('switch', { name: '使用 备用', checked: false });
  // Its key changed since the list was read, so it is not the one the user saw.
  fireEvent.click(await other());
  expect(await screen.findByText('备用 现在不能用于这个工具，没有启用。')).toBeTruthy();
  expect(bind).not.toHaveBeenCalled();
  await waitFor(async () => expect(await other()).toHaveProperty('disabled', false));
  fireEvent.click(await other());
  await waitFor(() =>
    expect(bind).toHaveBeenCalledWith(
      expect.objectContaining({
        credential_id: 'cred_B',
        credential_revision: '1',
        expected_binding_revision: '2',
        expected_candidate_set_revision: '9',
        expected_entity_revision: '3',
      }),
    ),
  );
});

test('a slot whose requirements changed asks for the key to be chosen again', async () => {
  const changed = structuredClone(definition);
  const [instance] = changed.payload.versions[0]!.instances;
  instance!.credential_slot_binding.rebind_required_reason = 'credential_slot_changed' as never;
  stub({ refreshToolProjection: vi.fn().mockResolvedValue({ ok: true, value: changed }) });
  render(<HttpCredentials toolId={TOOL_ID as never} onClose={vi.fn()} />);
  expect((await screen.findByRole('alert')).textContent).toContain('凭据要求变了');
  expect(await screen.findByRole('switch', { name: '使用 搜索服务', checked: false })).toBeTruthy();
});
