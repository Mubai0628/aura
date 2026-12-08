import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';

import { Segmented } from './Segmented';
import { SwitchRow } from './SettingRow';

afterEach(cleanup);

test('pressing an option’s own words changes it; the space beside them does not', () => {
  const change = vi.fn();
  const { container } = render(
    <SwitchRow checked={false} hint="发送时自动找出相关的记忆" name="辅助召回" onChange={change} />,
  );
  fireEvent.click(container.querySelector('.hint-name')!);
  expect(change).not.toHaveBeenCalled();
  fireEvent.click(container.querySelector('.hint-words')!);
  expect(change).toHaveBeenCalledExactlyOnceWith(true);
  // The hint describes the switch, and only the words bring it up (hint-name.css).
  const described = screen.getByRole('switch', { name: '辅助召回' });
  expect(document.getElementById(described.getAttribute('aria-describedby')!)?.textContent).toBe(
    '发送时自动找出相关的记忆',
  );
});

test('a switch whose value is not known yet cannot be changed', () => {
  const change = vi.fn();
  const { container } = render(<SwitchRow checked={undefined} name="辅助召回" onChange={change} />);
  fireEvent.click(container.querySelector('.hint-words')!);
  expect(change).not.toHaveBeenCalled();
});

test('short choices answer the pointer and the arrow keys', async () => {
  const user = userEvent.setup();
  const change = vi.fn();
  render(
    <Segmented
      label="语义关联"
      options={[
        ['off', '关闭'],
        ['local', '本地'],
        ['online', '在线'],
      ]}
      value="local"
      onChange={change}
    />,
  );
  await user.click(screen.getByRole('radio', { name: '关闭' }));
  expect(change).toHaveBeenLastCalledWith('off');
  await user.keyboard('{ArrowRight}');
  expect(change).toHaveBeenLastCalledWith('online');
  change.mockClear();
  await user.click(screen.getByRole('radio', { name: '本地' }));
  expect(change).not.toHaveBeenCalled();
});
