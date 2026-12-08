import { useState } from 'react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { isP04MainParams } from '../../../shared/p04-validation';
import { SessionGrantDialog } from './SessionGrantDialog';
import type { useSecurityControl } from '../security-control-store';
afterEach(cleanup);

/**
 * The Native session consent route is a separate management entry, so every case
 * has to stub it. A missing stub would make the dialog crash rather than exercise
 * the behaviour the case is about, which is why the default here is an empty list
 * instead of "absent".
 */
const consentStub = {
  listNetworkSessionConsents: async () => ({ ok: true, value: [] }),
  listFileSessionConsents: async () => ({ ok: true, value: [] }),
  listMemorySessionConsents: async () => ({ ok: true, value: [] }),
  listNativeSessionConsents: async () => ({ ok: true, value: [] }),
  revokeNativeSessionConsent: async () => ({ ok: true, value: null }),
};

beforeEach(() => {
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
      },
    },
  });
});
function Fixture() {
  const [open, setOpen] = useState(false);
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        会话授权管理
      </button>
      {open && (
        <SessionGrantDialog
          security={security}
          sessionId="session"
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}
test.each(['close', 'backdrop', 'escape'])(
  'grant management closes using %s and returns focus',
  async (method) => {
    const user = userEvent.setup();
    render(<Fixture />);
    const trigger = screen.getByRole('button', { name: '会话授权管理' });
    await user.click(trigger);
    const dialog = screen.getByRole('dialog', { name: '会话授权管理' });
    expect(dialog).toBeTruthy();
    if (method === 'close') await user.click(screen.getByRole('button', { name: '关闭' }));
    else if (method === 'backdrop') fireEvent.mouseDown(dialog.closest('.modal-backdrop')!);
    else await user.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  },
);

test('switching sessions does not keep the previous directory grants', async () => {
  let release: (() => void) | undefined;
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: ({ session_id }: { session_id: string }) => {
          if (session_id === 'session-a') {
            return Promise.resolve({
              ok: true,
              value: [
                {
                  id: 'grant-a',
                  display_path: 'C:\\only-a',
                  target_kind: 'directory',
                  recursive_scope: false,
                  lifecycle: 'active',
                  capabilities: ['read'],
                  term: 'session',
                  availability: 'in_force',
                },
              ],
            });
          }
          return new Promise((resolve) => {
            release = () => resolve({ ok: true, value: [] });
          });
        },
        revokeExternalGrant: async () => ({ ok: true, value: null }),
      },
    },
  });
  function Switcher() {
    const [sessionId, setSessionId] = useState('session-a');
    const security = {
      permission: { session_id: sessionId },
      loading: false,
      grants: [],
    } as unknown as ReturnType<typeof useSecurityControl>;
    return (
      <>
        <button type="button" onClick={() => setSessionId('session-b')}>
          切换会话
        </button>
        <SessionGrantDialog security={security} sessionId={sessionId} onClose={() => undefined} />
      </>
    );
  }
  render(<Switcher />);
  expect(await screen.findByText(/only-a/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '切换会话' }));
  expect(screen.queryByText(/only-a/)).toBeNull();
  // Scoped to the directory list: the Native consent section has its own loading
  // status, and a switch has to clear both.
  expect(screen.getByText('正在读取目录与工作区授权…')).toBeTruthy();
  release?.();
});

test('a failed directory grant read is not shown as an empty list', async () => {
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: false, error: { message: 'unavailable' } }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect((await screen.findByRole('alert')).textContent).toBe('目录授权没有读到，请点“重试”。');
  expect(screen.getByRole('button', { name: '重试' })).toBeTruthy();
});

test('an in-force Native session consent is listed and can be withdrawn', async () => {
  const revoked: string[] = [];
  const commands: Array<{ grant_id: string; correlation_id: string }> = [];
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
        listNativeSessionConsents: async () => ({
          ok: true,
          value: [
            {
              grant_id: 'grant-native',
              grant_revision: '1',
              approval_id: 'approval-native',
              scope: {
                session_id: 'session',
                workspace_id: 'workspace',
                approved_shell: 'powershell',
                shells: ['powershell', 'cmd'],
                principal_id: 'principal',
                approved_permission_revision: 1,
                core_runtime_instance_id: 'runtime',
                approved_operation_fingerprint: { algorithm: 'sha256', hex: 'a'.repeat(64) },
              },
              availability: 'in_force',
              issued_at: '2026-09-27T00:00:00Z',
              approved_through: '2026-09-27T00:10:00Z',
              revoked_at: null,
              backend_id: 'windows-user-native-v1',
            },
          ],
        }),
        revokeNativeSessionConsent: async (request: {
          grant_id: string;
          correlation_id: string;
        }) => {
          commands.push(request);
          revoked.push(request.grant_id);
          return { ok: true, value: null };
        },
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  const withdraw = await screen.findByRole('button', { name: '撤销 Shell 运行批准' });
  expect(screen.getByText(/PowerShell 与 CMD/)).toBeTruthy();
  expect(screen.getByText(/首次批准 PowerShell/)).toBeTruthy();
  // No explanations.
  expect(
    screen.queryByText(/管理当前会话可使用的授权|按旧规则保留为历史记录|模式切换后仍有效/u),
  ).toBeNull();
  fireEvent.click(withdraw);
  expect(revoked).toEqual(['grant-native']);
  expect(
    isP04MainParams('security.native_session_consent.revoke', {
      ...commands[0],
      session_id: 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAV',
      grant_id: 'pgr_01ARZ3NDEKTSV4RRFFQ69G5FAV',
    }),
    'the real Preload accepts the generated withdrawal identity',
  ).toBe(true);
});

test('a consent approved for one Shell names the whole covered range', async () => {
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
        listNativeSessionConsents: async () => ({
          ok: true,
          value: [
            {
              grant_id: 'grant-native',
              grant_revision: '1',
              approval_id: 'approval-native',
              scope: {
                session_id: 'session',
                workspace_id: 'workspace',
                approved_shell: 'cmd',
                shells: ['powershell', 'cmd'],
                principal_id: 'principal',
                approved_permission_revision: 1,
                core_runtime_instance_id: 'runtime',
                approved_operation_fingerprint: { algorithm: 'sha256', hex: 'a'.repeat(64) },
              },
              availability: 'in_force',
              issued_at: '2026-09-27T00:00:00Z',
              approved_through: '2026-09-27T00:10:00Z',
              revoked_at: null,
              backend_id: 'windows-user-native-v1',
            },
          ],
        }),
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect(await screen.findByText(/PowerShell 与 CMD/)).toBeTruthy();
  // The tool the user confirmed is named separately from the range it covers.
  expect(screen.getByText(/首次批准 CMD/)).toBeTruthy();
});

test('a revoked Native session consent is shown without a withdrawal button', async () => {
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
        listNativeSessionConsents: async () => ({
          ok: true,
          value: [
            {
              grant_id: 'grant-native',
              grant_revision: '2',
              approval_id: 'approval-native',
              scope: {
                session_id: 'session',
                workspace_id: 'workspace',
                approved_shell: 'cmd',
                shells: ['powershell', 'cmd'],
                principal_id: 'principal',
                approved_permission_revision: 1,
                core_runtime_instance_id: 'runtime',
                approved_operation_fingerprint: { algorithm: 'sha256', hex: 'a'.repeat(64) },
              },
              availability: 'revoked',
              issued_at: '2026-09-27T00:00:00Z',
              approved_through: '2026-09-27T00:10:00Z',
              revoked_at: '2026-09-27T00:05:00Z',
              backend_id: 'windows-user-native-v1',
            },
          ],
        }),
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect(await screen.findByText(/已撤销/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: '撤销 Shell 运行批准' })).toBeNull();
});

test('a consent from an earlier Core run reads as superseded, never as pending', async () => {
  // The restarted Core is a state the person has to be able to tell apart from "not yet
  // in effect": the first ends the consent, the second says it is about to start. Showing
  // the first as the second is how a dead authorization looked alive.
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
        listNativeSessionConsents: async () => ({
          ok: true,
          value: [
            {
              grant_id: 'grant-native',
              grant_revision: '1',
              approval_id: 'approval-native',
              scope: {
                session_id: 'session',
                workspace_id: 'workspace',
                approved_shell: 'powershell',
                shells: ['powershell', 'cmd'],
                principal_id: 'principal',
                approved_permission_revision: 1,
                core_runtime_instance_id: 'runtime',
                approved_operation_fingerprint: { algorithm: 'sha256', hex: 'a'.repeat(64) },
              },
              availability: 'superseded',
              issued_at: '2026-09-27T00:00:00Z',
              approved_through: '2026-09-27T00:10:00Z',
              revoked_at: null,
              backend_id: 'windows-user-native-v1',
            },
          ],
        }),
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect(await screen.findByText(/已失效，Core 已重启/)).toBeTruthy();
  expect(screen.queryByText('尚未生效')).toBeNull();
  expect(screen.queryByRole('button', { name: '撤销 Shell 运行批准' })).toBeNull();
});

test('a directory grant says what it allows and until when, in words', async () => {
  const expires = new Date();
  expires.setHours(16, 0, 0, 0);
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({
          ok: true,
          value: [
            {
              availability: 'in_force',
              capabilities: ['read', 'write', 'model_egress'],
              display_path: 'D:\\Docs',
              expires_at: expires.toISOString(),
              id: 'egr_1',
              recursive_scope: true,
              target_kind: 'directory',
              term: 'session',
            },
          ],
        }),
        revokeExternalGrant: async () => ({
          ok: false,
          error: { code: 'x', message: 'y' },
        }),
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect(
    await screen.findByText('目录及其下内容 · 本会话，至 16:00 · 读取、写入、发给模型'),
  ).toBeTruthy();
  expect(screen.getByText('D:\\Docs')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '撤销目录授权' }));
  expect(
    await screen.findByText('目录授权没有撤销，这个目录仍可访问；列表已重新读取，请核对后再撤销。'),
  ).toBeTruthy();
});

test('a Shell approval row reads in words, and a withdrawal without an answer can be pressed again', async () => {
  const issued = new Date();
  issued.setHours(9, 30, 0, 0);
  const commands: string[] = [];
  Object.assign(window, {
    aura: {
      v1: {
        ...consentStub,
        listExternalGrants: async () => ({ ok: true, value: [] }),
        revokeExternalGrant: async () => ({ ok: true, value: null }),
        listNativeSessionConsents: async () => ({
          ok: true,
          value: [
            {
              grant_id: 'grant-native',
              grant_revision: '1',
              approval_id: 'approval-native',
              scope: {
                session_id: 'session',
                workspace_id: 'workspace',
                lifetime: 'legacy_runtime',
                approved_shell: 'cmd',
                shells: ['cmd'],
                principal_id: 'principal',
                approved_permission_revision: 1,
                core_runtime_instance_id: 'runtime',
                approved_operation_fingerprint: { algorithm: 'sha256', hex: 'a'.repeat(64) },
              },
              availability: 'in_force',
              issued_at: issued.toISOString(),
              approved_through: issued.toISOString(),
              revoked_at: null,
              backend_id: 'windows-user-native-v1',
            },
          ],
        }),
        revokeNativeSessionConsent: async (request: { correlation_id: string }) => {
          commands.push(request.correlation_id);
          return {
            ok: false,
            error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
          };
        },
      },
    },
  });
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants: [],
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  const withdraw = await screen.findByRole('button', { name: '撤销 Shell 运行批准' });
  expect(
    screen.getByText(/· 旧版批准，Aura Core 重启或权限设置变化后失效 · 批准于 09:30$/u),
  ).toBeTruthy();
  expect(screen.queryByText(/确认窗|T\d\d:\d\d/u)).toBeNull();
  fireEvent.click(withdraw);
  expect(
    await screen.findByText(
      '撤销没有确认完成（Aura Core 没有及时回复），这项 Shell 运行批准可能仍然有效。可以再点一次撤销，不会重复撤销。',
    ),
  ).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '撤销 Shell 运行批准' }));
  await waitFor(() => expect(commands).toHaveLength(2));
  expect(commands[1]).toBe(commands[0]);
});

test('a withdrawal that reaches the workspace says so on its button', async () => {
  const grants = [{ id: 'grant', revoked_at: null, capabilities: ['git_write'] }];
  const security = {
    permission: { session_id: 'session' },
    loading: false,
    grants,
  } as unknown as ReturnType<typeof useSecurityControl>;
  render(<SessionGrantDialog security={security} sessionId="session" onClose={() => undefined} />);
  expect(await screen.findByText('修改 Git 仓库')).toBeTruthy();
  const withdraw = screen.getByRole('button', { name: '撤销' });
  expect(withdraw.getAttribute('aria-description')).toBe('也影响这个工作区的其他会话');
  expect(withdraw.dataset.tip).toBe('撤销，也影响这个工作区的其他会话');
});
