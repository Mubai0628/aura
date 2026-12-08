import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

/** An approval's details, opened when they are not yet, by the name of each fact. */
export async function approvalDetails(): Promise<Record<string, string | undefined>> {
  const open = await screen.findByRole('button', { name: '详情' });
  if (open.getAttribute('aria-expanded') !== 'true') await userEvent.click(open);
  const list = screen.getByLabelText('审批详情');
  return Object.fromEntries(
    within(list)
      .getAllByRole('term')
      .map((term) => [term.textContent, term.nextElementSibling?.textContent ?? undefined]),
  );
}
