import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { McpServerConfig, McpServerDetail, McpServerView } from '@aura/contracts/generated';
import { McpSettings } from './McpSettings';

const config = (id: string, extra: Partial<McpServerConfig> = {}): McpServerConfig => ({
  id,
  display_name: `${id} 服务器`,
  transport: { type: 'stdio', command: `C:\\Tools\\${id}.exe`, arguments: ['--stdio'] },
  enabled: true,
  trusted_fingerprint: `${id}-fingerprint`,
  startup_timeout_ms: 30_000,
  call_timeout_ms: 120_000,
  available_for_subagents: false,
  ...extra,
});
const view = (id: string, extra: Partial<McpServerView> = {}): McpServerView => ({
  config: config(id),
  state: 'ready',
  fingerprint: `${id}-fingerprint`,
  resolved_command: { path: `C:\\Tools\\${id}.exe`, sha256: `${id}-sha256` },
  problems: [],
  running_instances: 0,
  tool_count: 3,
  ...extra,
});
const registry = (servers: McpServerView[], revision = 5) => ({
  ok: true,
  value: { revision, servers },
});
const detail = (server: McpServerView, extra: Partial<McpServerDetail> = {}): McpServerDetail => ({
  server,
  tools: [
    {
      canonical_name: `mcp.${server.config.id}.echo`,
      wire_name: 'echo',
      title: null,
      description: 'Echo the text back',
    },
  ],
  skipped_tools: [],
  stderr: [],
  ...extra,
});

const api = {
  listMcpServers: vi.fn(),
  previewMcpServer: vi.fn(),
  describeMcpServer: vi.fn(),
  saveMcpServer: vi.fn(),
  trustMcpServer: vi.fn(),
  untrustMcpServer: vi.fn(),
  setMcpServerEnabled: vi.fn(),
  restoreMcpPluginDefault: vi.fn(),
  removeMcpServer: vi.fn(),
  refreshMcpServer: vi.fn(),
  setMcpSecret: vi.fn(),
};
const servers = () => [
  view('files'),
  view('notes', { config: config('notes', { enabled: false }), state: 'disabled' }),
  view('fresh', {
    config: config('fresh', { enabled: false, trusted_fingerprint: null }),
    state: 'not_trusted',
    tool_count: null,
  }),
  view('moved', { state: 'config_changed', fingerprint: 'moved-new-fingerprint' }),
];
beforeEach(() => {
  for (const mock of Object.values(api)) mock.mockReset();
  api.listMcpServers.mockResolvedValue(registry(servers()));
  api.describeMcpServer.mockImplementation(async ({ id }: { id: string }) => ({
    ok: true,
    value: detail(view(id)),
  }));
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: api } });
});
afterEach(cleanup);

const rowOf = (name: string) =>
  screen.getByText(name, { selector: 'strong' }).closest('li') as HTMLElement;
const switchOf = (name: string) =>
  screen.getByRole<HTMLButtonElement>('switch', { name: `启用 ${name}` });
/** The server's dialog, opened with its row's 配置. */
const details = async (name: string) => {
  await userEvent.click(within(rowOf(name)).getByRole('button', { name: `配置 ${name}` }));
  return screen.getByRole('dialog', { name });
};

test('lists servers with their state, and only a trusted server offers a switch', async () => {
  render(<McpSettings coreReady />);
  expect(await screen.findByText('files 服务器', { selector: 'strong' })).toBeTruthy();
  expect(within(rowOf('files 服务器')).getByText('3 个工具')).toBeTruthy();
  expect(switchOf('files 服务器').ariaChecked).toBe('true');
  expect(switchOf('notes 服务器').ariaChecked).toBe('false');
  expect(switchOf('notes 服务器').disabled).toBe(false);
  expect(within(rowOf('fresh 服务器')).getByText('未信任').title).toBe('未信任，不会启动');
  expect(within(rowOf('moved 服务器')).getByText('有变化').title).toBe('配置已变化，需要重新信任');
  // The page has no warning; the trust section carries one sentence.
  expect(screen.queryByRole('note')).toBeNull();
  // An untrusted or changed server is trusted first, never switched on as if it would run.
  for (const name of ['fresh 服务器', 'moved 服务器']) {
    expect(switchOf(name).disabled).toBe(true);
    expect(switchOf(name).ariaChecked).toBe('false');
  }
  expect(screen.getByRole('button', { name: '查看并信任 fresh 服务器' })).toBeTruthy();
  expect(screen.getByRole('button', { name: '查看并重新信任 moved 服务器' })).toBeTruthy();
});

test('a row is the server in one line; its dialog holds the rest and closes', async () => {
  const user = userEvent.setup();
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  const row = rowOf('files 服务器');
  expect(within(row).getByText('C:\\Tools\\files.exe --stdio')).toBeTruthy();
  expect(
    within(row)
      .getAllByRole('button')
      .map((button) => button.ariaLabel),
  ).toEqual(['配置 files 服务器']);
  const dialog = await details('files 服务器');
  for (const name of ['测试连接', '编辑', '撤销信任', '移除 files 服务器'])
    expect(within(dialog).getByRole('button', { name })).toBeTruthy();
  expect(within(dialog).getByText('可用 · 3 个工具')).toBeTruthy();
  // Its tools are there without another press.
  expect(
    within(await within(dialog).findByRole('region', { name: 'files 服务器 的工具' })).getByText(
      'mcp.files.echo',
    ),
  ).toBeTruthy();
  await user.click(within(dialog).getByRole('button', { name: '关闭' }));
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('trust shows what will run and trusts exactly the shown fingerprint', async () => {
  const user = userEvent.setup();
  api.trustMcpServer.mockResolvedValue(
    registry([view('files'), view('fresh', { state: 'starting', tool_count: null })], 6),
  );
  render(<McpSettings coreReady />);
  await screen.findByText('fresh 服务器', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '查看并信任 fresh 服务器' }));
  const shown = screen.getByRole('dialog', { name: 'fresh 服务器' });
  const dialog = within(shown).getByRole('region', { name: '信任 fresh 服务器' });
  expect(dialog.textContent).toContain('C:\\Tools\\fresh.exe');
  expect(dialog.textContent).toContain('SHA-256 fresh-sha256');
  expect(dialog.textContent).toContain('参数：--stdio');
  expect(dialog.textContent).toContain('能做你能做的事');
  await user.click(within(dialog).getByRole('button', { name: '信任并启用' }));
  expect(api.trustMcpServer).toHaveBeenCalledWith({
    id: 'fresh',
    expected_fingerprint: 'fresh-fingerprint',
    expected_revision: 5,
  });
  expect(await within(shown).findByText('已信任并启用 fresh 服务器')).toBeTruthy();
  expect(within(shown).getByText('正在启动并列出工具…')).toBeTruthy();
  expect(within(rowOf('fresh 服务器')).getByText('正在启动')).toBeTruthy();
});

test('adding a server checks it, saves it untrusted and never trusts it on save', async () => {
  const user = userEvent.setup();
  api.previewMcpServer.mockResolvedValue({
    ok: true,
    value: {
      fingerprint: 'new-fingerprint',
      resolved_command: { path: 'C:\\Tools\\git-mcp.exe', sha256: 'abc' },
      problems: [],
    },
  });
  const added = view('git', {
    config: config('git', { enabled: false, trusted_fingerprint: null }),
    state: 'not_trusted',
  });
  api.saveMcpServer.mockResolvedValue(registry([...servers(), added], 6));
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '添加服务器' }));
  const form = screen.getByRole('form', { name: '添加 MCP 服务器' });
  await user.type(within(form).getByLabelText('ID'), 'git');
  await user.type(within(form).getByLabelText('显示名'), 'git 服务器');
  await user.type(within(form).getByLabelText('命令'), 'C:\\Tools\\git-mcp.exe');
  await user.type(within(form).getByLabelText('参数'), '--repo{enter}.');
  await user.click(within(form).getByRole('button', { name: '检查' }));
  expect(await within(form).findByText('可以使用')).toBeTruthy();
  expect(within(form).getByText('C:\\Tools\\git-mcp.exe', { selector: 'code' })).toBeTruthy();
  await user.click(within(form).getByRole('button', { name: '保存' }));
  expect(api.saveMcpServer).toHaveBeenCalledWith({
    server: expect.objectContaining({
      id: 'git',
      display_name: 'git 服务器',
      transport: {
        type: 'stdio',
        command: 'C:\\Tools\\git-mcp.exe',
        arguments: ['--repo', '.'],
        working_directory: null,
        environment: [],
      },
      enabled: false,
      trusted_fingerprint: null,
    }),
    replaces: null,
    expected_revision: 5,
  });
  expect(await screen.findByText('已保存 git；信任后才会启动')).toBeTruthy();
  expect(api.trustMcpServer).not.toHaveBeenCalled();
});

test('editing in the dialog keeps the server ID and names the server it replaces', async () => {
  const user = userEvent.setup();
  api.saveMcpServer.mockResolvedValue(registry(servers(), 6));
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  const dialog = await details('files 服务器');
  await user.click(within(dialog).getByRole('button', { name: '编辑' }));
  const form = within(dialog).getByRole('form', { name: '编辑 files 服务器' });
  expect(within(form).getByLabelText('ID')).toHaveProperty('disabled', true);
  const name = within(form).getByLabelText('显示名');
  await user.clear(name);
  await user.type(name, '文件');
  await user.click(within(form).getByRole('button', { name: '保存' }));
  expect(api.saveMcpServer).toHaveBeenCalledWith(
    expect.objectContaining({
      server: expect.objectContaining({ id: 'files', display_name: '文件', enabled: true }),
      replaces: 'files',
      expected_revision: 5,
    }),
  );
  // Saved, the dialog shows the server again with the outcome.
  expect(await within(dialog).findByText('已保存 files')).toBeTruthy();
  expect(within(dialog).queryByRole('form')).toBeNull();
  expect(within(dialog).getByRole('button', { name: '编辑' })).toBeTruthy();
});

test('switching, untrusting and removing name the shown revision; removal asks first', async () => {
  const user = userEvent.setup();
  api.setMcpServerEnabled.mockResolvedValue(registry(servers(), 6));
  api.untrustMcpServer.mockResolvedValue(registry(servers(), 7));
  api.removeMcpServer.mockResolvedValue(registry(servers().slice(1), 8));
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  await user.click(switchOf('files 服务器'));
  expect(api.setMcpServerEnabled).toHaveBeenCalledWith({
    id: 'files',
    expected_revision: 5,
    enabled: false,
  });
  expect(await screen.findByText('已停用 files 服务器')).toBeTruthy();
  const dialog = await details('files 服务器');
  // The page's earlier outcome is not repeated in a dialog opened afterwards.
  expect(within(dialog).queryByRole('status')).toBeNull();
  await user.click(within(dialog).getByRole('button', { name: '撤销信任' }));
  expect(api.untrustMcpServer).toHaveBeenCalledWith({ id: 'files', expected_revision: 6 });
  await user.click(within(dialog).getByRole('button', { name: '移除 files 服务器' }));
  const confirm = within(dialog).getByRole('group', { name: /^移除 files 服务器？/u });
  expect(confirm.textContent).toContain('程序文件不会被删除');
  expect(api.removeMcpServer).not.toHaveBeenCalled();
  await user.click(within(confirm).getByRole('button', { name: '移除' }));
  expect(api.removeMcpServer).toHaveBeenCalledWith({ id: 'files', expected_revision: 7 });
  await waitFor(() =>
    expect(screen.queryByText('files 服务器', { selector: 'strong' })).toBeNull(),
  );
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByRole('status').textContent).toBe('已移除 files 服务器');
});

test('a removed server’s dialog stays closed when the list has a server of that ID again', async () => {
  const user = userEvent.setup();
  // Added again at once: the list after the removal still has it.
  api.removeMcpServer.mockResolvedValue(registry(servers(), 6));
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  const dialog = await details('files 服务器');
  await user.click(within(dialog).getByRole('button', { name: '移除 files 服务器' }));
  const confirm = within(dialog).getByRole('group', { name: /^移除 files 服务器？/u });
  await user.click(within(confirm).getByRole('button', { name: '移除' }));
  expect(await screen.findByText('已移除 files 服务器')).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
});

test("a refusal shows Core's sentence and reads the list again", async () => {
  const user = userEvent.setup();
  api.setMcpServerEnabled.mockResolvedValue({
    ok: false,
    error: { message: 'mcp.revision_changed: 服务器列表已被修改，请刷新后再操作' },
  });
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  await user.click(switchOf('files 服务器'));
  expect(await screen.findByText('服务器列表已被修改，请刷新后再操作')).toBeTruthy();
  await waitFor(() => expect(api.listMcpServers).toHaveBeenCalledTimes(2));
});

test('testing the connection lists the tools, and a failed start shows its error output', async () => {
  const user = userEvent.setup();
  const files = view('files');
  api.refreshMcpServer.mockResolvedValueOnce({ ok: true, value: detail(files) });
  api.describeMcpServer.mockResolvedValue({ ok: true, value: detail(files) });
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  const dialog = await details('files 服务器');
  await user.click(within(dialog).getByRole('button', { name: '测试连接' }));
  expect(await within(dialog).findByText('files 服务器 连接成功，列出 1 个工具')).toBeTruthy();
  const panel = await within(dialog).findByRole('region', { name: 'files 服务器 的工具' });
  expect(within(panel).getByText('mcp.files.echo')).toBeTruthy();

  const failed = view('files', { state: 'failed', last_error: '服务器进程已退出（退出码 3）' });
  api.refreshMcpServer.mockResolvedValueOnce({
    ok: true,
    value: detail(failed, { tools: [], stderr: ['fixture: exiting at start'] }),
  });
  api.describeMcpServer.mockResolvedValue({
    ok: true,
    value: detail(failed, { tools: [], stderr: ['fixture: exiting at start'] }),
  });
  await user.click(within(dialog).getByRole('button', { name: '测试连接' }));
  expect(
    await within(dialog).findByText('files 服务器 没有连接成功：服务器进程已退出（退出码 3）'),
  ).toBeTruthy();
});

test('nothing is offered before Core is ready', () => {
  render(<McpSettings coreReady={false} />);
  expect(screen.getByText('Aura Core 还没有就绪，现在读不到 MCP 服务器。')).toBeTruthy();
  expect(screen.getByRole('button', { name: '添加服务器' })).toHaveProperty('disabled', true);
  expect(api.listMcpServers).not.toHaveBeenCalled();
});

test('an HTTP server is added by its address and its trust says where calls go', async () => {
  const user = userEvent.setup();
  const url = 'http://127.0.0.1:7000/mcp';
  const http = config('web', {
    transport: { type: 'http', url, headers: [{ name: 'X-Team', value: 'docs' }] },
    enabled: false,
    trusted_fingerprint: null,
  });
  const added = view('web', {
    config: http,
    state: 'not_trusted',
    resolved_command: null,
    tool_count: null,
  });
  api.previewMcpServer.mockResolvedValue({
    ok: true,
    value: { fingerprint: 'web-fingerprint', resolved_command: null, problems: [] },
  });
  api.saveMcpServer.mockResolvedValue(registry([...servers(), added], 6));
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '添加服务器' }));
  const form = screen.getByRole('form', { name: '添加 MCP 服务器' });
  await user.type(within(form).getByLabelText('ID'), 'web');
  await user.type(within(form).getByLabelText('显示名'), 'web 服务器');
  await user.click(within(form).getByRole('radio', { name: 'HTTP' }));
  await user.type(within(form).getByLabelText('地址'), url);
  await user.type(within(form).getByLabelText('请求头'), 'X-Team: docs');
  await user.click(within(form).getByRole('button', { name: '检查' }));
  expect(await within(form).findByText(url, { selector: 'code' })).toBeTruthy();
  await user.click(within(form).getByRole('button', { name: '保存' }));
  expect(api.saveMcpServer).toHaveBeenCalledWith(
    expect.objectContaining({
      server: expect.objectContaining({
        id: 'web',
        transport: { type: 'http', url, headers: [{ name: 'X-Team', value: 'docs' }] },
        trusted_fingerprint: null,
      }),
    }),
  );
  await user.click(screen.getByRole('button', { name: '查看并信任 web 服务器' }));
  const dialog = screen.getByRole('region', { name: '信任 web 服务器' });
  expect(dialog.textContent).toContain('信任后 Aura 会连接');
  expect(dialog.textContent).toContain(url);
  expect(dialog.textContent).toContain('请求头 X-Team: docs');
  expect(dialog.textContent).toContain('工具调用的参数会发到这个地址；只信任你了解的服务器。');
  expect(dialog.textContent).not.toContain('能做你能做的事');
});

test('a plugin’s server the user changed says so, is switched here and gets its plugin’s configuration back', async () => {
  const user = userEvent.setup();
  const brought = view('kit-files', { plugin: 'kit', plugin_changed: true, state: 'ready' });
  api.listMcpServers.mockResolvedValue(registry([brought]));
  api.restoreMcpPluginDefault.mockResolvedValue(
    registry([view('kit-files', { plugin: 'kit', state: 'ready' })], 6),
  );
  api.setMcpServerEnabled.mockResolvedValue(registry([brought], 7));
  render(<McpSettings coreReady />);
  await screen.findByText('kit-files 服务器', { selector: 'strong' });
  const row = rowOf('kit-files 服务器');
  expect(within(row).getByText('已修改')).toBeTruthy();
  await user.click(switchOf('kit-files 服务器'));
  expect(api.setMcpServerEnabled).toHaveBeenCalledWith({
    id: 'kit-files',
    expected_revision: 5,
    enabled: false,
  });
  const dialog = await details('kit-files 服务器');
  await user.click(within(dialog).getByRole('button', { name: '恢复插件默认' }));
  expect(api.restoreMcpPluginDefault).toHaveBeenCalledWith({
    id: 'kit-files',
    expected_revision: 7,
  });
  expect((await within(dialog).findByRole('status')).textContent).toContain(
    '已恢复 kit-files 服务器 的插件配置',
  );
  expect(within(rowOf('kit-files 服务器')).queryByText('已修改')).toBeNull();
});

test('a plugin’s server is edited here, trusted and removed with its plugin, and its secrets entered here', async () => {
  const user = userEvent.setup();
  const secretId = 'crd_01M55FF84C9XFN71FZ0GS9967Y';
  const brought = view('kit-files', {
    plugin: 'kit',
    config: config('kit-files', {
      transport: {
        type: 'stdio',
        command: 'C:/Aura/plugins/packages/kit/bin/server.exe',
        arguments: [],
        secret_environment: [{ name: 'GITHUB_TOKEN', secret_id: secretId }],
      },
    }),
    state: 'invalid',
    problems: ['密钥还没有设置：GITHUB_TOKEN'],
  });
  api.listMcpServers.mockResolvedValue(registry([brought]));
  api.setMcpSecret.mockResolvedValue({ ok: true, value: { secret_id: secretId } });
  render(<McpSettings coreReady />);
  await screen.findByText('kit-files 服务器', { selector: 'strong' });
  const row = rowOf('kit-files 服务器');
  expect(within(row).getByText('插件 kit')).toBeTruthy();
  expect(within(row).getByText('密钥还没有设置：GITHUB_TOKEN')).toBeTruthy();
  const dialog = await details('kit-files 服务器');
  expect(within(dialog).getByRole('button', { name: '编辑' })).toBeTruthy();
  expect(
    within(dialog).queryByRole('button', { name: /^(移除|撤销信任|恢复插件默认)/u }),
  ).toBeNull();
  expect(within(dialog).queryByText('已修改')).toBeNull();
  await user.type(within(dialog).getByLabelText('GITHUB_TOKEN'), 'token-value');
  await user.click(within(dialog).getByRole('button', { name: '保存 GITHUB_TOKEN' }));
  const [request, bytes] = api.setMcpSecret.mock.calls[0] as [unknown, Uint8Array];
  expect(request).toEqual({ server_id: 'kit-files', secret_id: secretId });
  expect(bytes.length).toBe('token-value'.length);
  expect((await within(dialog).findByRole('status')).textContent).toContain('已保存 GITHUB_TOKEN');
});

test("saving a plugin server's empty secret asks for it and sends nothing", async () => {
  const user = userEvent.setup();
  const secretId = 'crd_01M55FF84C9XFN71FZ0GS9967Y';
  api.listMcpServers.mockResolvedValue(
    registry([
      view('kit-files', {
        plugin: 'kit',
        config: config('kit-files', {
          transport: {
            type: 'stdio',
            command: 'C:/Aura/plugins/packages/kit/bin/server.exe',
            arguments: [],
            secret_environment: [{ name: 'GITHUB_TOKEN', secret_id: secretId }],
          },
        }),
        state: 'invalid',
        problems: ['密钥还没有设置：GITHUB_TOKEN'],
      }),
    ]),
  );
  render(<McpSettings coreReady />);
  await screen.findByText('kit-files 服务器', { selector: 'strong' });
  const dialog = await details('kit-files 服务器');
  await user.click(within(dialog).getByRole('button', { name: '保存 GITHUB_TOKEN' }));
  expect(await within(dialog).findByText('请先填写 GITHUB_TOKEN。')).toBeTruthy();
  expect(api.setMcpSecret).not.toHaveBeenCalled();
});
test('discarding a changed MCP form on escape cannot save or trust the server', async () => {
  const user = userEvent.setup();
  render(<McpSettings coreReady />);
  await screen.findByText('files 服务器', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '添加服务器' }));
  const form = screen.getByRole('form', { name: '添加 MCP 服务器' });
  await user.type(within(form).getByLabelText('ID'), 'temp');
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('button', { name: '舍弃' }));
  expect(form.isConnected).toBe(false);
  expect(api.saveMcpServer).not.toHaveBeenCalled();
  expect(api.trustMcpServer).not.toHaveBeenCalled();
});
