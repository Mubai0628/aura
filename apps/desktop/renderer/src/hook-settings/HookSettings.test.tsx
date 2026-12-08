import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type {
  HookDefinition,
  HookEntryView,
  HookInvocationView,
  HookPreview,
} from '@aura/contracts/generated';
import { HookSettings } from './HookSettings';

const definition = (name: string, extra: Partial<HookDefinition> = {}): HookDefinition => ({
  name,
  version: '1.0.0',
  description: `${name} 说明`,
  kind: 'user',
  failure_policy: 'fail_open',
  timeout_ms: 10_000,
  events: ['tool.before_call'],
  command: { type: 'executable', path: 'bin/hook.exe', arguments: [] },
  tools: ['fs.write'],
  ...extra,
});
const entry = (name: string, extra: Partial<HookEntryView> = {}): HookEntryView => ({
  path: `C:\\hooks\\${name}`,
  enabled: true,
  state: 'ready',
  definition: definition(name),
  fingerprint: `${name}-fingerprint-0123456789`,
  trusted_fingerprint: `${name}-fingerprint-0123456789`,
  problems: [],
  ...extra,
});
const registry = (entries: HookEntryView[], revision = 3) => ({
  ok: true,
  value: { revision, entries },
});
const preview = (name: string, extra: Partial<HookPreview> = {}): HookPreview => ({
  path: `C:\\hooks\\${name}`,
  definition: definition(name),
  files: [
    { path: 'hook.toml', bytes: 210 },
    { path: 'bin/hook.exe', bytes: 52_000 },
  ],
  fingerprint: `${name}-new-fingerprint-abcdef`,
  problems: [],
  registered: false,
  ...extra,
});

const api = {
  listHooks: vi.fn(),
  previewHook: vi.fn(),
  trustHook: vi.fn(),
  untrustHook: vi.fn(),
  setHookEnabled: vi.fn(),
  removeHook: vi.fn(),
  moveHook: vi.fn(),
  listHookInvocations: vi.fn(),
  selectHookDirectory: vi.fn(),
};
beforeEach(() => {
  for (const mock of Object.values(api)) mock.mockReset();
  api.listHooks.mockResolvedValue(
    registry([
      entry('guard'),
      entry('notes', { enabled: false, state: 'disabled' }),
      entry('changed', { state: 'content_changed', fingerprint: 'other-fingerprint' }),
    ]),
  );
  api.previewHook.mockImplementation(async ({ path }: { path: string }) => ({
    ok: true,
    value: preview(path.split('\\').at(-1)!, { registered: true }),
  }));
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: api } });
});
afterEach(cleanup);

const rowOf = (name: string) =>
  screen.getByText(name, { selector: 'strong' }).closest('li') as HTMLElement;
const switchOf = (name: string) =>
  screen.getByRole<HTMLButtonElement>('switch', { name: `启用 ${name}` });
/** The Hook's dialog, opened with its row's 配置. */
const details = async (name: string) => {
  await userEvent.click(within(rowOf(name)).getByRole('button', { name: `配置 ${name}` }));
  return screen.getByRole('dialog', { name });
};

test('lists Hooks in execution order with their state; the identity warning waits for trust', async () => {
  render(<HookSettings coreReady />);
  expect(await screen.findByText('guard', { selector: 'strong' })).toBeTruthy();
  const order = within(screen.getByRole('list', { name: 'Hook 执行顺序' }))
    .getAllByRole('listitem')
    .map((item) => within(item).getByText(/./u, { selector: 'strong' }).textContent);
  expect(order).toEqual(['guard', 'notes', 'changed']);
  expect(switchOf('guard').ariaChecked).toBe('true');
  expect(switchOf('notes').ariaChecked).toBe('false');
  expect(within(rowOf('changed')).getByText('有变化').title).toBe('内容已变化，需要重新信任');
  expect(within(rowOf('guard')).getByText('guard 说明')).toBeTruthy();
  // The page has no warning; the review before trusting carries one sentence.
  expect(screen.queryAllByRole('note')).toHaveLength(0);
  // A changed Hook offers re-trust; its switch is off and cannot pretend that it runs.
  expect(switchOf('changed')).toMatchObject({ ariaChecked: 'false', disabled: true });
  expect(screen.getByRole('button', { name: '查看变化并重新信任 changed' })).toBeTruthy();
  expect(screen.getByRole('button', { name: '上移 guard' })).toHaveProperty('disabled', true);
  expect(screen.getByRole('button', { name: '下移 changed' })).toHaveProperty('disabled', true);
  const dialog = await details('guard');
  expect(within(dialog).getByText('工具调用前')).toBeTruthy();
  expect(within(dialog).getByText('只对这些工具：fs.write')).toBeTruthy();
  expect(within(dialog).getByText('C:\\hooks\\guard')).toBeTruthy();
  await userEvent.click(within(dialog).getByRole('button', { name: '关闭' }));
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('adding a Hook previews the chosen folder and trusts exactly the shown fingerprint', async () => {
  const user = userEvent.setup();
  api.selectHookDirectory.mockResolvedValue({ ok: true, value: { path: 'C:\\hooks\\fresh' } });
  api.previewHook.mockResolvedValue({ ok: true, value: preview('fresh') });
  api.trustHook.mockResolvedValue(registry([entry('guard'), entry('fresh')], 4));
  render(<HookSettings coreReady />);
  await screen.findByText('guard', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '添加 Hook' }));
  const panel = await screen.findByRole('dialog', { name: 'fresh' });
  expect(api.previewHook).toHaveBeenCalledWith({ path: 'C:\\hooks\\fresh' });
  expect(await within(panel).findByText('运行包内程序 bin/hook.exe')).toBeTruthy();
  expect(within(panel).getByText('用户 Hook · 失败时放行')).toBeTruthy();
  expect(within(panel).getByText('包内文件 2')).toBeTruthy();
  await user.click(within(panel).getByRole('button', { name: '信任并启用' }));
  expect(api.trustHook).toHaveBeenCalledWith({
    path: 'C:\\hooks\\fresh',
    expected_fingerprint: 'fresh-new-fingerprint-abcdef',
    enabled: true,
    expected_revision: 3,
  });
  expect(await screen.findByText('已信任并启用 fresh')).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.getByText('fresh', { selector: 'strong' })).toBeTruthy();
});

test('a cancelled folder dialog changes nothing, and a broken package cannot be trusted', async () => {
  const user = userEvent.setup();
  api.selectHookDirectory.mockResolvedValueOnce({ ok: true, value: { path: null } });
  render(<HookSettings coreReady />);
  await screen.findByText('guard', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '添加 Hook' }));
  expect(api.previewHook).not.toHaveBeenCalled();
  api.selectHookDirectory.mockResolvedValueOnce({ ok: true, value: { path: 'C:\\hooks\\bad' } });
  api.previewHook.mockResolvedValueOnce({
    ok: true,
    value: preview('bad', {
      definition: null,
      fingerprint: null,
      files: [],
      problems: ['缺少 hook.toml'],
    }),
  });
  await user.click(screen.getByRole('button', { name: '添加 Hook' }));
  const panel = await screen.findByRole('dialog', { name: 'bad' });
  expect((await within(panel).findByRole('alert')).textContent).toContain('缺少 hook.toml');
  expect(within(panel).queryByRole('button', { name: '信任并启用' })).toBeNull();
  expect(api.trustHook).not.toHaveBeenCalled();
});

test('re-trusting a changed Hook keeps its on/off choice and a stale revision reloads', async () => {
  const user = userEvent.setup();
  api.listHooks.mockResolvedValue(
    registry([entry('changed', { enabled: false, state: 'content_changed' })]),
  );
  api.trustHook.mockResolvedValue({
    ok: false,
    error: { message: 'hooks.revision_changed: Hook 列表已被修改，请刷新后再操作' },
  });
  render(<HookSettings coreReady />);
  await user.click(await screen.findByRole('button', { name: '查看变化并重新信任 changed' }));
  const dialog = screen.getByRole('dialog', { name: 'changed' });
  expect((await within(dialog).findByRole('note')).textContent).toContain('以你的身份运行');
  await user.click(within(dialog).getByRole('button', { name: '重新信任' }));
  expect(api.trustHook).toHaveBeenCalledWith(expect.objectContaining({ enabled: false }));
  expect((await within(dialog).findByRole('alert')).textContent).toBe(
    'Hook 列表已被修改，请刷新后再操作',
  );
  await waitFor(() => expect(api.listHooks).toHaveBeenCalledTimes(2));
});

test('switching, untrusting, moving and removing name the revision shown', async () => {
  const user = userEvent.setup();
  const after = registry([entry('guard')], 4);
  for (const mock of [api.setHookEnabled, api.untrustHook, api.moveHook, api.removeHook])
    mock.mockResolvedValue(after);
  render(<HookSettings coreReady />);
  await screen.findByText('guard', { selector: 'strong' });
  await user.click(switchOf('notes'));
  expect(api.setHookEnabled).toHaveBeenCalledWith({
    path: 'C:\\hooks\\notes',
    enabled: true,
    expected_revision: 3,
  });
  await screen.findByText('已启用 notes');
  const guard = await details('guard');
  await user.click(within(guard).getByRole('button', { name: '撤销信任' }));
  expect(api.untrustHook).toHaveBeenCalledWith({ path: 'C:\\hooks\\guard', expected_revision: 4 });
  expect(await within(guard).findByText('已撤销对 guard 的信任')).toBeTruthy();
  await user.click(within(guard).getByRole('button', { name: '关闭' }));
  api.listHooks.mockResolvedValue(registry([entry('guard'), entry('notes')], 5));
  await user.click(screen.getByRole('button', { name: '刷新' }));
  await screen.findByText('notes', { selector: 'strong' });
  await user.click(screen.getByRole('button', { name: '下移 guard' }));
  expect(api.moveHook).toHaveBeenCalledWith({
    path: 'C:\\hooks\\guard',
    direction: 'down',
    expected_revision: 5,
  });
  await user.click(within(await details('guard')).getByRole('button', { name: '移除 guard' }));
  const confirm = screen.getByRole('group', { name: /从列表移除 guard/u });
  expect(confirm.textContent).toContain('不会删除它的文件夹');
  await user.click(within(confirm).getByRole('button', { name: '移除' }));
  expect(api.removeHook).toHaveBeenCalledWith({ path: 'C:\\hooks\\guard', expected_revision: 4 });
  expect(await screen.findByText('已从列表移除 guard，文件夹未删除')).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('recent calls show outcome, reason and stderr for one Hook', async () => {
  const user = userEvent.setup();
  const call = (extra: Partial<HookInvocationView>): HookInvocationView => ({
    invocation_id: 'hki_1',
    path: 'C:\\hooks\\guard',
    hook_name: 'guard',
    hook_version: '1.0.0',
    fingerprint: 'guard-fingerprint-0123456789',
    event: 'tool.before_call',
    started_at: '2026-10-17T08:00:00Z',
    duration_ms: 42,
    outcome: 'blocked',
    effect: 'action_blocked',
    reason: '不许写 .env',
    ...extra,
  });
  api.listHookInvocations.mockResolvedValue({
    ok: true,
    value: {
      invocations: [
        call({}),
        call({
          invocation_id: 'hki_2',
          outcome: 'failed',
          failure: 'timed_out',
          effect: 'none',
          reason: '超过 10 秒',
          stderr: 'still waiting',
        }),
      ],
      statistics: null,
    },
  });
  render(<HookSettings coreReady />);
  await screen.findByText('guard', { selector: 'strong' });
  await user.click(within(await details('guard')).getByRole('button', { name: '最近调用' }));
  const calls = await screen.findByRole('region', { name: 'guard 的最近调用' });
  expect(api.listHookInvocations).toHaveBeenCalledWith({
    path: 'C:\\hooks\\guard',
    turn_task_id: null,
    limit: 20,
  });
  expect(await within(calls).findByText('原因：不许写 .env')).toBeTruthy();
  expect(within(calls).getByText('动作已被阻止')).toBeTruthy();
  expect(within(calls).getByText('失败（超时）')).toBeTruthy();
  expect(within(calls).getByText('still waiting')).toBeTruthy();
});

test('nothing is requested before Core is ready', () => {
  render(<HookSettings coreReady={false} />);
  expect(screen.getByRole('status').textContent).toContain('还没有就绪');
  expect(api.listHooks).not.toHaveBeenCalled();
  expect(screen.getByRole('button', { name: '添加 Hook' })).toHaveProperty('disabled', true);
});

test('a plugin’s Hook is listed after the user’s own, switched here, and trusted and removed with its plugin', async () => {
  api.listHooks.mockResolvedValue(
    registry([
      entry('guard'),
      entry('checker', { path: 'C:\\Aura\\plugins\\packages\\kit\\hooks\\checker', plugin: 'kit' }),
    ]),
  );
  render(<HookSettings coreReady />);
  await screen.findByText('checker', { selector: 'strong' });
  const row = rowOf('checker');
  expect(within(row).getByText('插件 kit')).toBeTruthy();
  for (const name of ['上移 checker', '下移 checker'])
    expect(within(row).queryByRole('button', { name })).toBeNull();
  expect(switchOf('checker')).toMatchObject({ ariaChecked: 'true', disabled: false });
  const dialog = await details('checker');
  for (const name of ['重新信任', '撤销信任', '移除 checker'])
    expect(within(dialog).queryByRole('button', { name })).toBeNull();
  expect(api.previewHook).not.toHaveBeenCalled();
  // The user's own Hook cannot be moved below a plugin's.
  expect(
    (within(rowOf('guard')).getByRole('button', { name: '下移 guard' }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
});

test('a trusted Hook shows its files and asks for no trust; one that cannot be read says why', async () => {
  api.previewHook.mockResolvedValueOnce({
    ok: true,
    value: preview('guard', { registered: true, fingerprint: 'guard-fingerprint-0123456789' }),
  });
  render(<HookSettings coreReady />);
  await screen.findByText('guard', { selector: 'strong' });
  const dialog = await details('guard');
  expect(await within(dialog).findByText('包内文件 2')).toBeTruthy();
  expect(within(dialog).queryByRole('button', { name: '重新信任' })).toBeNull();
  await userEvent.click(within(dialog).getByRole('button', { name: '关闭' }));
  api.previewHook.mockResolvedValueOnce({
    ok: false,
    error: { code: 'hooks.unreadable', message: 'gone' },
  });
  expect((await within(await details('notes')).findByRole('alert')).textContent).toBe(
    '没有读到这个 Hook；请确认它的文件夹还在后重试。',
  );
});
