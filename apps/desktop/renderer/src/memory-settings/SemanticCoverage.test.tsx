import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { SemanticCoverage } from './SemanticCoverage';

afterEach(cleanup);

const none = { total: 0, covered: 0, withheld: 0, space_id: null, failure: null };
const show = (pending: boolean) =>
  render(
    <SemanticCoverage
      busy={false}
      error={undefined}
      local
      rebuild={vi.fn()}
      scope="global"
      value={{ ...none, pending }}
    />,
  );

test('vectors can be rebuilt before the notes have been counted', async () => {
  show(true);
  expect(screen.getByText('待补算')).toBeTruthy();
  expect(screen.queryByText('0/0')).toBeNull();
  await userEvent.click(screen.getByRole('button', { name: '重建向量' }));
  expect(screen.getByText('重建全局记忆向量？')).toBeTruthy();
});

test('a Vault without notes has no vectors to rebuild', () => {
  show(false);
  expect(screen.getByText('0/0')).toBeTruthy();
  expect(screen.getByRole('button', { name: '重建向量' })).toHaveProperty('disabled', true);
});
