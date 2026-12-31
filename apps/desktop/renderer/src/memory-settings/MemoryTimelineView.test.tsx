import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { MemoryTimelineView } from './MemoryTimelineView';
import type { useMemory } from './useMemory';

afterEach(cleanup);

test('turning the standing flag on and off uses each current note hash', async () => {
  const path = 'rules/amber-crate.md';
  const time = '2026-11-28T08:00:00Z';
  const id = 'standing-example';
  const vault = { scope: 'global', workspace_id: null } as const;
  const call = vi
    .fn()
    .mockResolvedValueOnce({
      entries: [
        {
          cursor: 'first',
          category: 'rules',
          event: {
            id,
            path,
            title: 'Amber crate',
            at: time,
            actor: 'external',
            action: 'external_create',
          },
        },
      ],
    })
    .mockResolvedValueOnce({
      notes: [
        {
          path,
          hash: 'original',
          note: {
            body: 'Synthetic rule.',
            metadata: {
              id,
              status: 'active',
              created_at: time,
              updated_at: time,
              confidence: 0.8,
            },
          },
        },
      ],
      missing_ids: [],
    })
    .mockResolvedValueOnce({ id, path, hash: 'marked', enabled: true })
    .mockResolvedValueOnce({ id, path, hash: 'unmarked', enabled: false });
  render(
    <MemoryTimelineView
      vault={vault}
      recent={[]}
      call={call as unknown as ReturnType<typeof useMemory>['call']}
    />,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole('checkbox', { name: '选择 Amber crate' }));
  await user.click(screen.getByRole('button', { name: '读取所选记忆' }));
  await user.click(await screen.findByText(path, { selector: 'summary' }));
  const toggle = screen.getByRole('switch', { name: '常驻 rules/amber-crate.md' });
  expect(toggle.getAttribute('aria-checked')).toBe('false');
  await user.click(toggle);
  expect(call).toHaveBeenNthCalledWith(3, 'memory.vault.standing.set', {
    vault,
    id,
    expected_hash: 'original',
    enabled: true,
  });
  expect(toggle.getAttribute('aria-checked')).toBe('true');
  await user.click(toggle);
  expect(call).toHaveBeenNthCalledWith(4, 'memory.vault.standing.set', {
    vault,
    id,
    expected_hash: 'marked',
    enabled: false,
  });
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});

test('selected notes display unknown fields and the real values of unmarked fields', async () => {
  const repaired = 'rules/repaired.md';
  const original = 'rules/original.md';
  const placeholder = '2026-11-28T08:00:00Z';
  const created = '2025-06-01T01:02:03Z';
  const updated = '2026-05-01T04:05:06Z';
  const entries = [
    { cursor: 'first', event: { id: 'repaired', title: '修复笔记', path: repaired } },
    { cursor: 'second', event: { id: 'original', title: '原有笔记', path: original } },
  ].map(({ event, ...row }) => ({
    ...row,
    event: { ...event, at: updated, actor: 'external', action: 'external_create' },
    category: 'rules',
  }));
  const call = vi.fn(async (command: string) => {
    if (command === 'memory.vault.timeline') return { entries, before: null, incomplete: false };
    return {
      missing_ids: [],
      unknown_fields: { repaired: ['created_at', 'updated_at', 'confidence'] },
      notes: [
        {
          path: repaired,
          note: {
            body: '修复笔记正文',
            metadata: {
              id: 'repaired',
              created_at: placeholder,
              updated_at: placeholder,
              confidence: 1,
            },
          },
        },
        {
          path: original,
          note: {
            body: '原有笔记正文',
            metadata: {
              id: 'original',
              created_at: created,
              updated_at: updated,
              confidence: 0.62,
            },
          },
        },
      ],
    };
  });
  render(
    <MemoryTimelineView
      vault={{ scope: 'project', workspace_id: 'workspace-test' }}
      recent={[]}
      call={call as unknown as ReturnType<typeof useMemory>['call']}
    />,
  );
  await userEvent.click(await screen.findByRole('checkbox', { name: '选择 修复笔记' }));
  await userEvent.click(screen.getByRole('checkbox', { name: '选择 原有笔记' }));
  await userEvent.click(screen.getByRole('button', { name: '读取所选记忆' }));
  const repairedSummary = await screen.findByText(repaired, { selector: 'summary' });
  const originalSummary = await screen.findByText(original, { selector: 'summary' });
  await userEvent.click(repairedSummary);
  await userEvent.click(originalSummary);
  const repairedDetails = repairedSummary.closest('details')!;
  const originalDetails = originalSummary.closest('details')!;
  expect(within(repairedDetails).getAllByText('未知')).toHaveLength(3);
  expect(repairedDetails.querySelector('time')).toBeNull();
  expect(Array.from(originalDetails.querySelectorAll('time'), (time) => time.dateTime)).toEqual([
    created,
    updated,
  ]);
  expect(within(originalDetails).getByText('0.62')).toBeTruthy();
  expect(within(originalDetails).queryByText('未知')).toBeNull();
});

test('same-tick double-click on standing toggle sends only one request', async () => {
  const path = 'rules/double-click.md';
  const time = '2026-11-28T08:00:00Z';
  const id = 'standing-double';
  const vault = { scope: 'global', workspace_id: null } as const;
  let resolveSet!: (value: unknown) => void;
  const call = vi
    .fn()
    .mockResolvedValueOnce({
      entries: [
        {
          cursor: 'first',
          category: 'rules',
          event: {
            id,
            path,
            title: 'Double',
            at: time,
            actor: 'external',
            action: 'external_create',
          },
        },
      ],
    })
    .mockResolvedValueOnce({
      notes: [
        {
          path,
          hash: 'h1',
          note: {
            body: 'Body.',
            metadata: { id, status: 'active', created_at: time, updated_at: time, confidence: 0.8 },
          },
        },
      ],
      missing_ids: [],
    })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSet = resolve;
        }),
    );
  render(
    <MemoryTimelineView
      vault={vault}
      recent={[]}
      call={call as unknown as ReturnType<typeof useMemory>['call']}
    />,
  );
  const user = userEvent.setup();
  await user.click(await screen.findByRole('checkbox', { name: '选择 Double' }));
  await user.click(screen.getByRole('button', { name: '读取所选记忆' }));
  await user.click(await screen.findByText(path, { selector: 'summary' }));
  const toggle = screen.getByRole<HTMLButtonElement>('switch', { name: `常驻 ${path}` });
  const { fireEvent } = await import('@testing-library/react');
  fireEvent.click(toggle);
  fireEvent.click(toggle);
  expect(call.mock.calls.filter(([cmd]) => cmd === 'memory.vault.standing.set')).toHaveLength(1);
  resolveSet({ id, path, hash: 'h2', enabled: true });
  await vi.waitFor(() => expect(toggle.disabled).toBe(false));
  expect(toggle.getAttribute('aria-checked')).toBe('true');
});
