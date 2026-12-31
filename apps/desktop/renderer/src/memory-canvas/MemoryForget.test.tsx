import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { MemoryForgetResult, MemoryForgottenNote } from '@aura/contracts/generated';
import { MemorySettings } from '../memory-settings/MemorySettings';
import {
  GLOBAL_VAULT,
  backend,
  memoryId,
  ok,
  pair,
  refused,
  withDetails,
} from './memory-page.test-support';

// Forgetting from the details panel or the context menu, undoing it, and the 遗忘记忆 page.

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const forgotten = (n: number, title: string, extra: Partial<MemoryForgottenNote> = {}) => ({
  id: memoryId(n),
  title,
  path: `notes/${n}.md`,
  hash: `f${n}`,
  forgotten_at: '2026-11-30T08:00:00Z',
  restore_to: 'active' as const,
  ...extra,
});

async function openDetails(title: RegExp) {
  await userEvent.click(await screen.findByRole('button', { name: '列表' }));
  const list = await screen.findByRole('list', { name: '记忆列表' });
  await userEvent.click(within(list).getByRole('button', { name: title }));
  return screen.findByRole('complementary', { name: '记忆详情' });
}

test('forgetting asks first, writes against the note hash, and 撤销 replays the inverse', async () => {
  const restore = { vault: GLOBAL_VAULT, id: memoryId(1), expected_hash: 'h1-forgotten' };
  const result: MemoryForgetResult = {
    id: memoryId(1),
    hash: 'h1-forgotten',
    status: 'forgotten',
    undo: { action: 'restore', request: restore },
  };
  const invoke = backend(
    () => pair,
    withDetails((command) =>
      command === 'memory.vault.forget'
        ? ok(result)
        : command === 'memory.vault.restore'
          ? ok({ ...result, hash: 'h1', status: 'active' })
          : undefined,
    ),
  );
  render(<MemorySettings coreReady />);
  const panel = await openDetails(/构建约定/u);
  await userEvent.click(within(panel).getByRole('button', { name: '遗忘这条记忆' }));
  const dialog = await screen.findByRole('dialog', { name: '遗忘这条记忆？' });
  expect(within(dialog).getByText(/文件仍留在 Vault 里/u)).toBeTruthy();
  expect(invoke.mock.calls.some(([command]) => command === 'memory.vault.forget')).toBe(false);

  await userEvent.click(within(dialog).getByRole('button', { name: '遗忘' }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('memory.vault.forget', {
      vault: GLOBAL_VAULT,
      id: memoryId(1),
      expected_hash: 'h1',
    }),
  );
  expect(await screen.findByText(/已遗忘“构建约定”/u)).toBeTruthy();
  expect(screen.queryByRole('complementary', { name: '记忆详情' })).toBeNull();
  expect(screen.queryByRole('button', { name: /构建约定/u })).toBeNull();
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  await userEvent.click(screen.getByRole('button', { name: '撤销' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('memory.vault.restore', restore));
  expect(await screen.findByText('已撤销遗忘')).toBeTruthy();
});

test('cancelling the question forgets nothing, and a refused forget says why', async () => {
  const invoke = backend(
    () => pair,
    withDetails((command) =>
      command === 'memory.vault.forget'
        ? refused('memory.conflict', '笔记已经变化，本次修改未覆盖新版本。请刷新后重新核对。')
        : undefined,
    ),
  );
  render(<MemorySettings coreReady />);
  const panel = await openDetails(/测试约定/u);
  await userEvent.click(within(panel).getByRole('button', { name: '遗忘这条记忆' }));
  await userEvent.click(
    within(await screen.findByRole('dialog')).getByRole('button', { name: '取消' }),
  );
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(invoke.mock.calls.some(([command]) => command === 'memory.vault.forget')).toBe(false);

  await userEvent.click(within(panel).getByRole('button', { name: '遗忘这条记忆' }));
  await userEvent.click(
    within(await screen.findByRole('dialog')).getByRole('button', { name: '遗忘' }),
  );
  expect(await screen.findByText(/笔记已经变化/u)).toBeTruthy();
  expect(screen.getByRole('button', { name: '撤销' }).hasAttribute('disabled')).toBe(true);
});

test('the 遗忘记忆 page lists all of a Vault and restores what is ticked', async () => {
  const invoke = backend(
    () => pair,
    (command, input: { after?: string | null }) => {
      if (command === 'memory.vault.forgotten')
        return ok(
          input.after
            ? { notes: [forgotten(3, '旧的部署步骤')], after: null }
            : {
                notes: [
                  forgotten(2, '旧的构建约定', { restore_to: 'superseded', forgotten_at: null }),
                ],
                after: 'cursor-1',
              },
        );
      if (command === 'memory.vault.restore')
        return ok({
          id: memoryId(2),
          hash: 'r2',
          status: 'superseded',
          undo: {
            action: 'forget',
            request: { vault: GLOBAL_VAULT, id: memoryId(2), expected_hash: 'r2' },
          },
        });
      return undefined;
    },
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  await userEvent.click(screen.getByRole('tab', { name: '遗忘记忆' }));
  const list = screen.getByRole('region', { name: '遗忘记忆' });
  expect(await within(list).findByText('旧的部署步骤')).toBeTruthy();
  expect(within(list).getByText('旧的构建约定').title).toBe(
    '旧的构建约定\nnotes/2.md\n遗忘时间未记录\n恢复后为已取代',
  );
  // The global view lists only the global Vault, all its pages.
  expect(
    invoke.mock.calls.flatMap(([command, input]) =>
      command === 'memory.vault.forgotten' ? [input] : [],
    ),
  ).toEqual([
    { vault: GLOBAL_VAULT, after: null },
    { vault: GLOBAL_VAULT, after: 'cursor-1' },
  ]);

  await userEvent.click(within(list).getByRole('checkbox', { name: '本页' }));
  await userEvent.click(within(list).getByRole('button', { name: '恢复选中的遗忘记忆' }));
  expect(await screen.findByText('已恢复 2 条记忆')).toBeTruthy();
  for (const n of [2, 3])
    expect(invoke).toHaveBeenCalledWith('memory.vault.restore', {
      vault: GLOBAL_VAULT,
      id: memoryId(n),
      expected_hash: `f${n}`,
    });
  await waitFor(() => expect(within(list).getByText('没有遗忘记忆')).toBeTruthy());
});

test('a note that cannot be restored stays in the list while the others go back', async () => {
  backend(
    () => pair,
    (command, input: { id?: string }) =>
      command === 'memory.vault.forgotten'
        ? ok({ notes: [forgotten(2, '改过的记忆'), forgotten(3, '旧的部署步骤')], after: null })
        : command === 'memory.vault.restore'
          ? input.id === memoryId(2)
            ? refused('memory.revision_conflict', '笔记已经变化，请刷新后重试。')
            : ok({})
          : undefined,
  );
  render(<MemorySettings coreReady />);
  await userEvent.click(await screen.findByRole('button', { name: '记忆设置' }));
  await userEvent.click(screen.getByRole('tab', { name: '遗忘记忆' }));
  const list = screen.getByRole('region', { name: '遗忘记忆' });
  await within(list).findByText('旧的部署步骤');
  await userEvent.click(within(list).getByRole('checkbox', { name: '本页' }));
  await userEvent.click(within(list).getByRole('button', { name: '恢复选中的遗忘记忆' }));
  expect(await screen.findByText(/笔记已经变化/u)).toBeTruthy();
  await waitFor(() => expect(within(list).queryByText('旧的部署步骤')).toBeNull());
  expect(within(list).getByText('改过的记忆')).toBeTruthy();
});
