import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { MemoryStandingNote } from '@aura/contracts/generated';
import { StandingNotes } from './StandingNotes';
import type { useMemory } from './useMemory';

afterEach(cleanup);

test('the standing settings list identifies a note withheld for credentials', async () => {
  const note: MemoryStandingNote = {
    id: 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV',
    title: 'Redwood checklist',
    path: 'rules/redwood-checklist.md',
    hash: '3b'.repeat(32),
    status: 'active',
    enabled: true,
    withheld_for_credentials: true,
  };
  const call = vi.fn().mockResolvedValue({ notes: [note] });
  render(
    <StandingNotes
      vault={{ scope: 'global' }}
      call={call as unknown as ReturnType<typeof useMemory>['call']}
    />,
  );
  const notice = await screen.findByText('疑似含凭据，未发送');
  expect(notice.title).toContain('Markdown');
  expect(notice.closest('li')?.textContent).toContain(note.title);
});

test('the settings list explains replacement and allows cancelling the recorded revision', async () => {
  const obsolete: MemoryStandingNote = {
    id: 'mem_01ARZ3NDEKTSV4RRFFQ69G5FAV',
    title: 'Amber crate',
    path: 'rules/amber-crate.md',
    hash: '1a'.repeat(32),
    status: 'superseded',
    enabled: true,
  };
  const removed = { ...obsolete, hash: 'cd'.repeat(32), enabled: false };
  const call = vi
    .fn()
    .mockResolvedValueOnce({ notes: [obsolete] })
    .mockResolvedValueOnce(removed);
  const selector = { scope: 'global' } as const;
  render(
    <StandingNotes
      vault={selector}
      call={call as unknown as ReturnType<typeof useMemory>['call']}
    />,
  );
  const user = userEvent.setup();
  expect(await screen.findByText('已被取代')).toBeTruthy();
  await user.click(screen.getByRole('checkbox', { name: 'Amber crate rules/amber-crate.md' }));
  await user.click(screen.getByRole('button', { name: '取消常驻选中的常驻笔记' }));
  expect(call).toHaveBeenNthCalledWith(2, 'memory.vault.standing.set', {
    vault: { ...selector, workspace_id: null },
    id: obsolete.id,
    expected_hash: obsolete.hash,
    enabled: false,
  });
  await waitFor(() => expect(screen.queryByText('已被取代')).toBeNull());
});
