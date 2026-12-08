import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { CommandEntry } from '@aura/contracts/generated';
import { CommandSettings } from './CommandSettings';

const entry = (
  name: string,
  source: CommandEntry['source'],
  extra: Partial<CommandEntry> = {},
): CommandEntry => ({
  name,
  title: `${name} 标题`,
  description: `${name} 说明`,
  kind: source === 'builtin' ? 'immediate' : 'prompt',
  source,
  argument_hint: null,
  template: source === 'builtin' ? null : `请处理 $ARGUMENTS（${name}）`,
  enabled: true,
  issue: null,
  location: source === 'builtin' ? null : `C:\\fixture\\${source}\\${name}`,
  revision: source === 'builtin' ? null : `${name}-rev`,
  ...extra,
});
const catalog = (commands: CommandEntry[]) => ({
  ok: true,
  value: { commands, user_directory: 'C:\\fixture\\user', workspace_directory: null },
});

const list = vi.fn(),
  setEnabled = vi.fn(),
  remove = vi.fn(),
  open = vi.fn();
beforeEach(() => {
  for (const mock of [list, setEnabled, remove, open]) mock.mockReset();
  list.mockResolvedValue(
    catalog([
      entry('help', 'builtin'),
      entry('review', 'user'),
      entry('notes', 'user', { enabled: false }),
      entry('broken', 'user', { issue: '缺少 template.md', template: null }),
      entry('deploy', 'workspace'),
    ]),
  );
  setEnabled.mockResolvedValue(catalog([]));
  remove.mockResolvedValue(catalog([]));
  open.mockResolvedValue({ ok: true, value: { completed: true, message: '已打开命令目录' } });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        listCommands: list,
        setCommandEnabled: setEnabled,
        deleteCommand: remove,
        openCommandDirectory: open,
      },
    },
  });
});
afterEach(cleanup);

const rowOf = (name: string) => screen.getByRole('listitem', { name: `/${name}` });
const switchOf = (name: string) =>
  screen.getByRole<HTMLButtonElement>('switch', { name: `启用 /${name}` });
/** Opens the command's dialog. */
const look = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole('button', { name: `查看 /${name}` }));
  return screen.getByRole('dialog', { name: `/${name}` });
};

test('lists my and the workspace commands with their state and shows a template', async () => {
  render(<CommandSettings coreReady workspaceId="workspace" />);
  const user = userEvent.setup();
  expect(await screen.findByRole('listitem', { name: '/review' })).toBeTruthy();
  expect(list).toHaveBeenCalledWith({ workspace_id: 'workspace' });
  expect(switchOf('review').ariaChecked).toBe('true');
  expect(switchOf('notes').ariaChecked).toBe('false');
  expect(within(rowOf('broken')).getByText('未提供').title).toBe('缺少 template.md');
  expect(switchOf('broken').disabled).toBe(true);
  expect(within(rowOf('deploy')).getByText('工作区')).toBeTruthy();
  const dialog = await look(user, 'deploy');
  expect(within(dialog).getByLabelText('/deploy 的模板').textContent).toBe(
    '请处理 $ARGUMENTS（deploy）',
  );
  expect(within(dialog).queryByRole('button', { name: '删除 /deploy' })).toBeNull();
});

test('turning a command off goes through the settings route for that source', async () => {
  const user = userEvent.setup();
  render(<CommandSettings coreReady workspaceId="workspace" />);
  await user.click(await screen.findByRole('switch', { name: '启用 /deploy' }));
  await waitFor(() =>
    expect(setEnabled).toHaveBeenCalledWith({
      workspace_id: 'workspace',
      name: 'deploy',
      source: 'workspace',
      enabled: false,
    }),
  );
  expect((await screen.findByRole('status')).textContent).toContain('已停用 /deploy');
});

test('a user command is removed only after confirming, at the revision shown', async () => {
  const user = userEvent.setup();
  render(<CommandSettings coreReady />);
  const dialog = await look(user, 'review');
  expect(dialog.textContent).toContain('C:\\fixture\\user\\review');
  await user.click(within(dialog).getByRole('button', { name: '删除 /review' }));
  const question = within(dialog).getByRole('group', { name: /删除 \/review 和它的文件夹？/u });
  expect(question.textContent).toContain('不能撤销');
  expect(remove).not.toHaveBeenCalled();
  await user.click(within(question).getByRole('button', { name: '删除' }));
  await waitFor(() =>
    expect(remove).toHaveBeenCalledWith({
      workspace_id: null,
      name: 'review',
      revision: 'review-rev',
    }),
  );
});

test('opening a folder asks Main by source and name, and reports what Main says', async () => {
  const user = userEvent.setup();
  open.mockResolvedValueOnce({
    ok: true,
    value: { completed: false, message: '此工作区还没有 .aura/commands 目录' },
  });
  render(<CommandSettings coreReady workspaceId="workspace" />);
  await user.click(await screen.findByRole('button', { name: '工作区命令目录' }));
  expect(open).toHaveBeenCalledWith({ workspace_id: 'workspace', source: 'workspace', name: null });
  expect((await screen.findByRole('alert')).textContent).toContain('还没有 .aura/commands');
  const dialog = await look(user, 'review');
  await user.click(within(dialog).getByRole('button', { name: '打开文件夹' }));
  expect(open).toHaveBeenLastCalledWith({
    workspace_id: 'workspace',
    source: 'user',
    name: 'review',
  });
});

test('without a ready Core nothing is read', () => {
  render(<CommandSettings coreReady={false} />);
  expect(screen.getByRole('status').textContent).toContain('还没有就绪');
  expect(list).not.toHaveBeenCalled();
});

test('a plugin’s commands carry its name, are switched here and removed with the plugin', async () => {
  list.mockResolvedValue(
    catalog([
      entry('help', 'builtin'),
      entry('review', 'user'),
      entry('summarize', 'plugin', { plugin: 'kit' }),
      entry('review', 'plugin', { plugin: 'kit', issue: '与已有的 /review 重名，未启用' }),
    ]),
  );
  render(<CommandSettings coreReady workspaceId={undefined} />);
  const user = userEvent.setup();
  expect(await screen.findAllByText('插件 kit')).toHaveLength(2);
  expect(screen.getByText('未提供').title).toBe('与已有的 /review 重名，未启用');
  expect(switchOf('summarize').disabled).toBe(false);
  const dialog = await look(user, 'summarize');
  expect(within(dialog).queryByRole('button', { name: '打开文件夹' })).toBeNull();
  expect(within(dialog).queryByRole('button', { name: '删除 /summarize' })).toBeNull();
});

/** Many commands of one kind draw a first page. */
test('many of my commands are drawn a page at a time', async () => {
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      observe() {}
      disconnect() {}
    },
  );
  list.mockResolvedValue(
    catalog(Array.from({ length: 100 }, (_, index) => entry(`mine-${index}`, 'user'))),
  );
  render(<CommandSettings coreReady />);
  await screen.findByRole('listitem', { name: '/mine-0' });
  expect(screen.getAllByText(/^\/mine-\d+$/u)).toHaveLength(40);
  // Unmounted first: a render after the stand-in is gone would build a real observer, and the
  // test environment has none.
  cleanup();
  vi.unstubAllGlobals();
});

test('a delete that did not go through names the command and says it is still there', async () => {
  const user = userEvent.setup();
  remove.mockResolvedValueOnce({
    ok: false,
    error: { code: 'commands.write_failed', message: 'Access is denied. (os error 5)' },
  });
  render(<CommandSettings coreReady />);
  const dialog = await look(user, 'review');
  await user.click(within(dialog).getByRole('button', { name: '删除 /review' }));
  await user.click(within(dialog).getByRole('button', { name: '删除' }));
  expect((await screen.findByRole('alert')).textContent).toBe(
    '删除 /review 没有完成，命令还在；请刷新后再试。',
  );
});

test('a switch whose answer did not come says it may have taken effect', async () => {
  const user = userEvent.setup();
  setEnabled.mockResolvedValueOnce({
    ok: false,
    error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
  });
  render(<CommandSettings coreReady workspaceId="workspace" />);
  await user.click(await screen.findByRole('switch', { name: '启用 /deploy' }));
  expect((await screen.findByRole('alert')).textContent).toBe(
    '没有等到 Aura Core 的答复（Aura Core 没有及时回复），停用 /deploy 可能已经生效；请刷新后核对。',
  );
  setEnabled.mockResolvedValueOnce({
    ok: false,
    error: { code: 'commands.write_failed', message: 'Access is denied. (os error 5)' },
  });
  await user.click(switchOf('notes'));
  expect((await screen.findByRole('alert')).textContent).toBe(
    '启用 /notes 没有完成，命令仍是停用的；请刷新后再试。',
  );
});
