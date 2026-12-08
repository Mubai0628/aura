import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { ComponentProps } from 'react';
import { SettingsView } from './SettingsView';
vi.mock('./ModelSettings', () => ({ ModelSettings: () => null }));
vi.mock('./ToolSettings', () => ({ ToolSettings: () => null }));
vi.mock('./settings-recovery/ConfigRecoveryPanel', () => ({ ConfigRecoveryPanel: () => null }));
vi.mock('./ProjectionCompatibilityNotice', () => ({ ProjectionCompatibilityNotice: () => null }));
afterEach(cleanup);

const navigation = () =>
  [...document.querySelectorAll('.settings-navigation button')].map((button) =>
    button.textContent?.trim(),
  );

test('通用 comes first, and the search finds it by what is on it', async () => {
  const change = vi.fn();
  render(
    <SettingsView
      coreReady={false}
      coreStatus={{ label: 'Core 未连接', tone: 'muted' }}
      onChangeSection={change}
      onClose={vi.fn()}
      onNotify={vi.fn()}
      onWithdrawNotice={vi.fn()}
      section="tools"
      security={{} as ComponentProps<typeof SettingsView>['security']}
    />,
  );
  expect(navigation().slice(0, 4)).toEqual(['通用', '模型', '工具', '高级功能']);
  await userEvent.click(screen.getByRole('button', { name: '通用' }));
  expect(change).toHaveBeenCalledWith('general');
  const search = screen.getByRole('searchbox');
  for (const words of ['PowerShell', 'git', '沙箱', '高帧']) {
    await userEvent.clear(search);
    await userEvent.type(search, words);
    expect(navigation()).toEqual(['通用']);
  }
});
