import { render, screen, cleanup, waitFor, within, act } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type {
  CheckpointReport,
  CheckpointItem,
  CheckpointQuery,
  CheckpointCommand,
} from '@aura/contracts/generated';
import { CheckpointStorage } from './CheckpointStorage';
import { MIB } from './checkpoint-format';

const usage = {
  bytes: 5 * MIB,
  pinned: 0,
  protected: 1,
  tasks: 2,
  reclaimable_bytes: 2 * MIB,
  reclaimable_tasks: 1,
};
const policy = {
  soft_limit_mib: 1024,
  hard_limit_mib: 2048,
  recent_tasks: 100,
  retention_days: 30,
};
const base: CheckpointReport = {
  revision: 'a'.repeat(64),
  policy,
  usage,
  used_bytes: 8 * MIB,
  charged_bytes: 9 * MIB,
  total_rows: 1,
  items: [{ kind: 'project', project: '示例项目', workspace_id: 'ws', usage }],
};
const task = {
  kind: 'task',
  session_id: 's',
  root_user_event_id: 'e',
  turn_task_id: 't',
  records: 3,
  updated_at_ms: 1767869150000,
  bytes: 2 * MIB,
  project: '示例项目',
  title: '验证改动',
  pinned: false,
  status: 'expired',
} as const;
const ok = <T,>(value: T) => ({ ok: true as const, value });

function mount() {
  const checkpoints = vi.fn(async ({ view, simulate }: CheckpointQuery) => {
    const items: CheckpointItem[] =
      view.scope === 'projects'
        ? base.items
        : view.scope === 'sessions'
          ? [{ kind: 'session', session_id: 's', title: '验证改动', usage }]
          : view.scope === 'pinned'
            ? [{ ...task, pinned: true, status: 'pinned' }]
            : [task, { ...task, root_user_event_id: 'e2', status: 'protected' }];
    return ok({
      ...base,
      items,
      total_rows: items.length,
      revision: simulate ? 'b'.repeat(64) : base.revision,
    });
  });
  const updateCheckpoints = vi.fn(async (request: CheckpointCommand) => {
    expect(request.expected_revision).toHaveLength(64);
    return ok({ removed_tasks: 0, released_bytes: 0 });
  });
  const changed = vi.fn();
  const previewAgentChanges = vi.fn(async () =>
    ok({ revision: 'r', entries: [], gaps: ['原操作已核对'] }),
  );
  vi.stubGlobal('aura', {
    v1: { storage: { checkpoints, updateCheckpoints }, previewAgentChanges },
  });
  render(<CheckpointStorage coreReady onUsageChange={changed} />);
  return { checkpoints, updateCheckpoints, previewAgentChanges, changed, user: userEvent.setup() };
}
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
const button = (name: string | RegExp) => screen.getByRole('button', { name });

test('drill down, review the intended turn and pin the original task; protect pending tasks', async () => {
  const { user, updateCheckpoints, previewAgentChanges } = mount();
  await user.click(await screen.findByRole('button', { name: /按项目查看/ }));
  await user.click(await screen.findByRole('button', { name: /示例项目/ }));
  await user.click(await screen.findByRole('button', { name: /验证改动/ }));
  const pending = await screen.findByText('受保护');
  expect(
    within(pending.closest('li')!)
      .getByRole('button', { name: '移除回退材料' })
      .hasAttribute('disabled'),
  ).toBe(true);
  await user.click(screen.getAllByRole('button', { name: /3 次记录/ })[0]!);
  await screen.findByText('原操作已核对');
  expect(previewAgentChanges).toHaveBeenCalledWith({ session_id: 's', turn_task_id: 't' });
  await user.keyboard('{Escape}');
  await user.click(screen.getAllByRole('button', { name: '固定检查点' })[0]!);
  await waitFor(() =>
    expect(updateCheckpoints).toHaveBeenCalledWith({
      expected_revision: base.revision,
      change: { action: 'pin', session_id: 's', root_user_event_id: 'e', pinned: true },
    }),
  );
  await user.click(button('已固定的检查点'));
  const unpin = await screen.findByRole('button', { name: '取消固定' });
  expect(button('移除回退材料').hasAttribute('disabled')).toBe(true);
  await user.click(unpin);
  expect(updateCheckpoints).toHaveBeenLastCalledWith({
    expected_revision: base.revision,
    change: { action: 'pin', session_id: 's', root_user_event_id: 'e', pinned: false },
  });
});

test('cancel keeps data and a rejected cleanup cannot repeat without refreshing', async () => {
  const { user, updateCheckpoints, changed } = mount();
  await screen.findByText(/可清理内容 2 MiB/);
  await user.click(button('清理可释放项'));
  const confirm = await screen.findByRole('dialog');
  expect(confirm.textContent).toContain('1 个任务，约 2 MiB');
  await user.keyboard('{Escape}');
  expect(updateCheckpoints).not.toHaveBeenCalled();
  updateCheckpoints.mockRejectedValueOnce(Error('stale'));
  await user.click(button('清理可释放项'));
  await user.click(button('清理'));
  await screen.findByRole('alert');
  expect(button('清理可释放项').hasAttribute('disabled')).toBe(true);
  expect(updateCheckpoints).toHaveBeenCalledTimes(1);
  expect(changed).not.toHaveBeenCalled();
  await user.click(button('刷新检查点'));
  await waitFor(() => expect(button('清理可释放项').hasAttribute('disabled')).toBe(false));
});

test('invalid limits do not leave the editor; previewing a policy is read-only until confirmed', async () => {
  const { user, checkpoints, updateCheckpoints } = mount();
  await screen.findByText(/可清理内容/);
  await user.click(button('保留策略'));
  const soft = screen.getByRole('spinbutton', { name: '开始回收' });
  await user.clear(soft);
  await user.type(soft, '2048');
  expect(screen.getByRole('alert').textContent).toContain('低于容量上限');
  expect(button('保存策略').hasAttribute('disabled')).toBe(true);
  await user.clear(soft);
  await user.type(soft, '800');
  await screen.findByText(/按新策略可清理/);
  const revised = { ...policy, soft_limit_mib: 800 };
  expect(checkpoints).toHaveBeenLastCalledWith({
    view: { scope: 'projects' },
    offset: 0,
    simulate: revised,
  });
  expect(updateCheckpoints).not.toHaveBeenCalled();
  await user.click(button('保存策略'));
  await waitFor(() =>
    expect(updateCheckpoints).toHaveBeenCalledWith({
      expected_revision: 'b'.repeat(64),
      change: { action: 'configure', policy: revised },
    }),
  );
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('discarding an unsaved policy or a late read does not change the profile', async () => {
  const { user, checkpoints, updateCheckpoints } = mount();
  await screen.findByText(/可清理内容/);
  await user.click(button('保留策略'));
  const days = screen.getByRole('spinbutton', { name: '普通记录保留天数' });
  await user.clear(days);
  await user.type(days, '7');
  await screen.findByText(/按新策略可清理/);
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('button', { name: /舍弃/ }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(updateCheckpoints).not.toHaveBeenCalled();
  let resolve!: (r: ReturnType<typeof ok<CheckpointReport>>) => void;
  checkpoints.mockImplementationOnce(
    () =>
      new Promise((r) => {
        resolve = r;
      }),
  );
  await user.click(button('已固定的检查点'));
  await user.click(button('上一级'));
  await waitFor(() => expect(button('保留策略').hasAttribute('disabled')).toBe(false));
  await act(async () => resolve(ok({ ...base, used_bytes: 653 * MIB })));
  expect(screen.queryByText(/653 MiB/)).toBeNull();
});

test('reloading a concurrent change returns focus to the fields without overwriting the policy', async () => {
  const { user, checkpoints, updateCheckpoints } = mount();
  await screen.findByText(/可清理内容/);
  await user.click(button('保留策略'));
  const days = screen.getByRole('spinbutton', { name: '普通记录保留天数' });
  checkpoints.mockResolvedValueOnce(ok({ ...base, policy: { ...policy, retention_days: 90 } }));
  await user.clear(days);
  await user.type(days, '14');
  await screen.findByText(/其他窗口已修改策略/);
  expect(button('保存策略').hasAttribute('disabled')).toBe(true);
  expect(days.hasAttribute('disabled')).toBe(true);
  expect(updateCheckpoints).not.toHaveBeenCalled();
  await user.click(button('载入最新值'));
  expect((days as HTMLInputElement).value).toBe('90');
  expect(document.activeElement).toBe(days);
  expect(button('保存策略').hasAttribute('disabled')).toBe(true);
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(updateCheckpoints).not.toHaveBeenCalled();
});
