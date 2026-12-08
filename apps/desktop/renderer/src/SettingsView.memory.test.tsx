import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { ComponentProps } from 'react';
import type { SettingsSection } from './app-shell-types';
import { SettingsView } from './SettingsView';
vi.mock('./ModelSettings', () => ({ ModelSettings: () => null }));
vi.mock('./ToolSettings', () => ({ ToolSettings: () => null }));
vi.mock('./settings-recovery/ConfigRecoveryPanel', () => ({ ConfigRecoveryPanel: () => null }));
vi.mock('./ProjectionCompatibilityNotice', () => ({ ProjectionCompatibilityNotice: () => null }));
afterEach(cleanup);
const view = (section: SettingsSection, change = vi.fn()) => (
  <SettingsView
    coreReady={false}
    coreStatus={{ label: 'Core 未连接', tone: 'muted' }}
    onChangeSection={change}
    onClose={vi.fn()}
    onNotify={vi.fn()}
    onWithdrawNotice={vi.fn()}
    section={section}
    security={{} as ComponentProps<typeof SettingsView>['security']}
  />
);
test('memory is a real settings section available from the existing navigation', async () => {
  const change = vi.fn();
  render(view('tools', change));
  await userEvent.click(screen.getByRole('button', { name: '记忆' }));
  expect(change).toHaveBeenCalledWith('memory');
});

test('every section opens at its top, however far the last one was scrolled', () => {
  const { container, rerender } = render(view('tools'));
  const pane = container.querySelector('.settings-content')!;
  pane.scrollTop = 700;
  rerender(view('models'));
  expect(container.querySelector('.settings-content')!.scrollTop).toBe(0);
});
