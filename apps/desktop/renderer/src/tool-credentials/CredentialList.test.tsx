import { SmallDialog } from '../ui/SmallDialog';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { ToolCredentialManagementTargetV1 } from '@aura/contracts/generated';
import { CredentialList } from './CredentialList';

afterEach(cleanup);

const target = {
  tool_instance_id: 'tin_01AAAAAAAAAAAAAAAAAAAAAAAA',
  expected_instance_revision: '1',
  credential_slot_key: 'api_key',
  placement: { placement: 'http_bearer_authorization' },
  workspace_id: null,
  session_id: null,
} as ToolCredentialManagementTargetV1;
const record = {
  credential_id: 'cred_01AAAAAAAAAAAAAAAAAAAAAAAA',
  credential_revision: '1',
  row_revision: '1',
  display_name: '测试凭据',
  state: 'configured',
  allowed_origins: ['https://api.example.com'],
};
const done = {
  ok: true,
  value: { credential: record, disposition: 'committed', cleanup_pending: false },
};
const unanswered = (details = {}) => ({
  ok: false,
  error: {
    code: 'command.outcome_unknown',
    terminal: 'failed',
    category: 'unavailable',
    details,
  },
});
const listed = (credentials: unknown[] = [record], pending: string[] = []) => ({
  ok: true,
  value: { credentials, pending_credential_ids: pending },
});

function setup(overrides = {}, props: Partial<Parameters<typeof CredentialList>[0]> = {}) {
  const api = {
    listToolCredentials: vi.fn().mockResolvedValue(listed()),
    createToolCredential: vi.fn().mockResolvedValue(done),
    rotateToolCredential: vi.fn().mockResolvedValue(done),
    clearToolCredential: vi.fn().mockResolvedValue(done),
    recoverToolCredential: vi.fn().mockResolvedValue(done),
    updateToolCredentialOrigins: vi.fn().mockResolvedValue(done),
    readToolCredentialOutcome: vi.fn(),
    ...overrides,
  };
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: api } });
  const onUse = vi.fn();
  const onStop = vi.fn();
  render(
    <SmallDialog title="工具设置" onClose={() => {}}>
      <CredentialList
        bound={null}
        disabled={false}
        target={target}
        onStop={onStop}
        onUse={onUse}
        {...props}
      />
    </SmallDialog>,
  );
  return { ...api, onUse, onStop };
}

const add = async (name: string, key: string) => {
  await screen.findByRole('switch', { name: '使用 测试凭据' });
  await userEvent.type(screen.getByLabelText('名称'), name);
  await userEvent.type(screen.getByLabelText('密钥'), key);
  await userEvent.click(screen.getByRole('button', { name: '添加凭据' }));
};
const button = (name: string) => screen.findByRole<HTMLButtonElement>('button', { name });

test('adding sends the key once, empties the field and wipes the handed bytes', async () => {
  const api = setup();
  await add('新工具凭据', 'synthetic-secret');
  await waitFor(() => expect(api.createToolCredential).toHaveBeenCalledTimes(1));
  expect(api.createToolCredential.mock.calls[0]?.[0].target).toEqual(target);
  expect([...api.createToolCredential.mock.calls[0]![1]]).toEqual(Array(16).fill(0));
  expect((screen.getByLabelText('密钥') as HTMLInputElement).value).toBe('');
  expect(await screen.findByText('已保存。')).toBeTruthy();
});

test('a key is changed under its own line, once, with its revision', async () => {
  const api = setup();
  await userEvent.click(await button('更换 测试凭据 的密钥'));
  await userEvent.type(screen.getByLabelText('测试凭据 的新密钥'), 'replacement-secret{Enter}');
  await waitFor(() => expect(api.rotateToolCredential).toHaveBeenCalledTimes(1));
  expect(api.rotateToolCredential.mock.calls[0]?.[0]).toEqual({
    target,
    credential_id: record.credential_id,
    expected_row_revision: record.row_revision,
  });
  expect([...api.rotateToolCredential.mock.calls[0]![1]]).toEqual(Array(18).fill(0));
  expect(screen.queryByLabelText('测试凭据 的新密钥')).toBeNull();
});

test('sites are changed as origins; one that is not is refused before anything is sent', async () => {
  const api = setup();
  await userEvent.click(await button('修改 测试凭据 的允许网站'));
  const sites = screen.getByLabelText('测试凭据 的允许网站');
  await userEvent.clear(sites);
  await userEvent.type(sites, 'example.org{Enter}');
  expect((await screen.findByRole('alert')).textContent).toContain('不是完整的网址');
  expect(api.updateToolCredentialOrigins).not.toHaveBeenCalled();
  await userEvent.clear(sites);
  await userEvent.type(sites, 'https://b.example https://a.example{Enter}');
  await waitFor(() =>
    expect(api.updateToolCredentialOrigins).toHaveBeenCalledWith({
      target,
      credential_id: record.credential_id,
      expected_row_revision: '1',
      allowed_origins: ['https://a.example', 'https://b.example'],
    }),
  );
});

test('clearing a key is asked about first and shows the new state', async () => {
  const api = setup({
    listToolCredentials: vi
      .fn()
      .mockResolvedValueOnce(listed())
      .mockResolvedValue(listed([{ ...record, state: 'revoked' }])),
  });
  await userEvent.click(await button('清除 测试凭据 的密钥'));
  expect(api.clearToolCredential).not.toHaveBeenCalled();
  await userEvent.click(await button('清除密钥'));
  await waitFor(() =>
    expect(api.clearToolCredential).toHaveBeenCalledWith({
      target,
      credential_id: record.credential_id,
      expected_row_revision: '1',
    }),
  );
  expect(await screen.findByText('已清除')).toBeTruthy();
  expect(screen.getByRole('switch', { name: '使用 测试凭据' })).toHaveProperty('disabled', true);
});

test('a clear Core refused without a sentence names the action and that the key is kept', async () => {
  setup({
    clearToolCredential: vi.fn().mockResolvedValue({
      ok: false,
      error: {
        category: 'internal',
        code: 'tool_credentials.failed',
        message: 'failed',
        details: {},
      },
    }),
  });
  await userEvent.click(await button('清除 测试凭据 的密钥'));
  await userEvent.click(await button('清除密钥'));
  expect(
    await screen.findByText('清除密钥没有完成，凭据保持原样；请点“重新读取”后再试。'),
  ).toBeTruthy();
});

test('an unfinished change offers only its recovery', async () => {
  const api = setup({
    listToolCredentials: vi.fn().mockResolvedValue(listed([record], [record.credential_id])),
  });
  await userEvent.click(await button('恢复 测试凭据'));
  expect(api.recoverToolCredential).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole('button', { name: '清除 测试凭据 的密钥' })).toBeNull();
  expect(screen.queryByRole('button', { name: '更换 测试凭据 的密钥' })).toBeNull();
});

test('an unanswered change stays locked, and is never sent again', async () => {
  const api = setup({ createToolCredential: vi.fn().mockResolvedValue(unanswered()) });
  await add('新工具凭据', 'synthetic-secret');
  await button('检查结果');
  await userEvent.click(await button('重新读取凭据'));
  expect(screen.getByLabelText('密钥')).toHaveProperty('disabled', true);
  expect((await button('添加凭据')).disabled).toBe(true);
  expect((await button('清除 测试凭据 的密钥')).disabled).toBe(true);
  expect(api.createToolCredential).toHaveBeenCalledTimes(1);
});

test.each(['committed', 'unknown'])(
  'recovering another credential does not replace the original receipt (%s)',
  async (recovery) => {
    const command = 'civ_01AAAAAAAAAAAAAAAAAAAAAAAA';
    const other = {
      ...record,
      credential_id: 'cred_01BBBBBBBBBBBBBBBBBBBBBBBB',
      display_name: '旧',
    };
    const api = setup({
      listToolCredentials: vi
        .fn()
        .mockResolvedValue(listed([record, other], [other.credential_id])),
      createToolCredential: vi
        .fn()
        .mockResolvedValue(unanswered({ command_invocation_id: command })),
      recoverToolCredential: vi
        .fn()
        .mockResolvedValue(
          recovery === 'committed'
            ? done
            : unanswered({ command_invocation_id: 'civ_01BBBBBBBBBBBBBBBBBBBBBBBB' }),
        ),
      readToolCredentialOutcome: vi.fn().mockResolvedValue({
        ok: true,
        value: { command_invocation_id: command, state: 'not_obtained', result: null },
      }),
    });
    await add('未确认凭据', 'synthetic-secret');
    await button('检查结果');
    await userEvent.click(await button('恢复 旧'));
    await waitFor(() => expect(api.recoverToolCredential).toHaveBeenCalledTimes(1));
    await userEvent.click(await button('检查结果'));
    await waitFor(() =>
      expect(api.readToolCredentialOutcome).toHaveBeenCalledWith({
        target,
        command_invocation_id: command,
      }),
    );
    expect((await button('添加凭据')).disabled).toBe(true);
    expect(api.createToolCredential).toHaveBeenCalledTimes(1);
  },
);

test('the switch uses a key or stops using it; a changed key is off until used again', async () => {
  const api = setup();
  await userEvent.click(await screen.findByRole('switch', { name: '使用 测试凭据' }));
  expect(api.onUse).toHaveBeenCalledWith(record);
  cleanup();
  const bound = { credential_id: record.credential_id, credential_revision: '1' } as never;
  const used = setup({}, { bound });
  await userEvent.click(
    await screen.findByRole('switch', { name: '使用 测试凭据', checked: true }),
  );
  expect(used.onStop).toHaveBeenCalledTimes(1);
  cleanup();
  const changed = listed([{ ...record, credential_revision: '2' }]);
  setup({ listToolCredentials: vi.fn().mockResolvedValue(changed) }, { bound });
  expect(await screen.findByRole('switch', { name: '使用 测试凭据', checked: false })).toBeTruthy();
  expect(screen.getByText('密钥已更换')).toBeTruthy();
});

test('a tool with one address cannot use a key that does not allow it', async () => {
  setup({}, { site: 'https://other.example' });
  expect(await screen.findByRole('switch', { name: '使用 测试凭据' })).toHaveProperty(
    'disabled',
    true,
  );
  expect((screen.getByLabelText('允许网站') as HTMLInputElement).value).toBe(
    'https://other.example',
  );
});
test('an unsaved credential edit stays private and discards on closing settings', async () => {
  const api = setup();
  await userEvent.click(await button('修改 测试凭据 的允许网站'));
  const sites = screen.getByLabelText('测试凭据 的允许网站');
  await userEvent.clear(sites);
  await userEvent.type(sites, 'https://example.net{Escape}');
  await userEvent.click(await button('舍弃'));
  expect(api.updateToolCredentialOrigins).not.toHaveBeenCalled();
});
