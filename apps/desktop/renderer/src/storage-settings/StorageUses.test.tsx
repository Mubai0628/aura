import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';
import type { StorageUse } from '@aura/contracts/generated';
import { arcs } from './arcs';
import { StorageUses } from './StorageUses';

const GIB = 1024 ** 3;
const uses: StorageUse[] = [
  { kind: 'sessions', bytes: 3 * GIB },
  { kind: 'execution', bytes: GIB },
  { kind: 'backups', bytes: 4 * GIB },
  { kind: 'memory', bytes: 1024 },
  { kind: 'window', bytes: 0 },
  { kind: 'worktrees', bytes: 0 },
  { kind: 'extensions', bytes: 0 },
  { kind: 'other', bytes: 0 },
];

afterEach(cleanup);

test('each kind that takes room is listed with its size and share, and the ring shows the total', () => {
  render(<StorageUses uses={uses} />);
  const list = screen.getByRole('list', { name: '占用明细' });
  expect(
    within(list)
      .getAllByRole('listitem')
      .map((row) => row.textContent),
  ).toEqual(['会话与索引3.00 GB37%', '执行记录1.00 GB12%', '备份4.00 GB50%', '记忆< 0.1 MB< 1%']);
  expect(screen.getByText('8.00 GB')).toBeTruthy();
});

test('pointing at a row or a slice shows that kind in the middle of the ring', () => {
  const { container } = render(<StorageUses uses={uses} />);
  const middle = () => container.querySelector('.storage-ring-words')?.textContent;
  expect(middle()).toBe('8.00 GB数据');
  const backups = screen.getByText('备份').closest('li')!;
  fireEvent.pointerEnter(backups);
  expect(middle()).toBe('4.00 GB备份');
  fireEvent.pointerLeave(backups);
  expect(middle()).toBe('8.00 GB数据');
  fireEvent.pointerEnter(container.querySelector('circle[data-kind="execution"]')!);
  expect(middle()).toBe('1.00 GB执行记录');
});

test('the slices fill the ring once, with a gap after each, and the smallest can still be seen', () => {
  const ring = arcs([3, 1, 4, 0.000001], 400);
  expect(ring.reduce((sum, { length }) => sum + length + 2, 0)).toBeCloseTo(400);
  expect(ring[3]!.length).toBeGreaterThanOrEqual(2);
  ring.slice(1).forEach((arc, at) => {
    expect(arc.from).toBeCloseTo(ring[at]!.from + ring[at]!.length + 2);
  });
  expect(arcs([5], 400)).toEqual([{ from: 0, length: 400 }]);
});
