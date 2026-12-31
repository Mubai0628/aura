import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { ComponentProps } from 'react';
import { SettingsView } from '../SettingsView';
import { getShortcuts, resetShortcutsForTests } from '../shortcuts/shortcut-store';
import { ShortcutSettings } from './ShortcutSettings';

vi.mock('../ModelSettings', () => ({ ModelSettings: () => null }));
vi.mock('../ToolSettings', () => ({ ToolSettings: () => null }));
vi.mock('../settings-recovery/ConfigRecoveryPanel', () => ({ ConfigRecoveryPanel: () => null }));
vi.mock('../ProjectionCompatibilityNotice', () => ({ ProjectionCompatibilityNotice: () => null }));

beforeEach(() => {
  localStorage.clear();
  resetShortcutsForTests();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        computer: {
          settings: vi.fn().mockResolvedValue({
            ok: true,
            value: {
              revision: 1,
              settings: {
                enabled: true,
                mode: 'child_session',
                pip_stop_keys: 'Ctrl+Alt+Q',
                models: [],
                always_allowed: [],
                added: [],
                screenshot_long_edge: 1568,
                paint_others: false,
                clipboard: false,
                system_keys: false,
              },
            },
          }),
          updateSettings: vi.fn().mockResolvedValue({
            ok: true,
            value: {
              revision: 2,
              settings: {
                enabled: true,
                mode: 'child_session',
                pip_stop_keys: 'Ctrl+Alt+W',
                models: [],
                always_allowed: [],
                added: [],
                screenshot_long_edge: 1568,
                paint_others: false,
                clipboard: false,
                system_keys: false,
              },
            },
          }),
        },
      },
    },
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

test('records, rejects reserved keys, resolves conflicts, clears, and resets shortcuts', async () => {
  const user = userEvent.setup();
  render(<ShortcutSettings coreReady />);

  expect(await screen.findByDisplayValue('Ctrl+Alt+Q')).toBeTruthy();

  const appendInput = screen.getByRole('textbox', { name: '直接追加发送快捷键' });
  expect((appendInput as HTMLInputElement).value).toBe('Ctrl+Enter');

  // Reserved system shortcut is refused.
  fireEvent.focus(appendInput);
  fireEvent.keyDown(appendInput, { key: 'c', code: 'KeyC', ctrlKey: true });
  expect((await screen.findByRole('alert')).textContent).toContain('系统编辑快捷键');
  expect(getShortcuts().appendSend).toBe('Ctrl+Enter');

  // Conflict offers one-click rebind.
  fireEvent.focus(appendInput);
  fireEvent.keyDown(appendInput, { key: 'p', code: 'KeyP', ctrlKey: true });
  expect((await screen.findByRole('alert')).textContent).toContain('文件');
  await user.click(screen.getByRole('button', { name: '改绑到此项' }));
  expect(getShortcuts().appendSend).toBe('Ctrl+P');
  expect(getShortcuts().toolFiles).toBe('');

  // Clear and restore all.
  await user.click(screen.getByRole('button', { name: '清空直接追加发送快捷键' }));
  expect(getShortcuts().appendSend).toBe('');

  await user.click(screen.getByRole('button', { name: '全部恢复默认' }));
  expect(getShortcuts().appendSend).toBe('Ctrl+Enter');
  expect(getShortcuts().toolFiles).toBe('Ctrl+P');
  await waitFor(() => expect(screen.getByRole('status').textContent).toContain('全部快捷键'));
});

test('SettingsView lists 快捷键 and Ctrl+F focuses the settings search input', async () => {
  const change = vi.fn();
  render(
    <SettingsView
      coreReady={false}
      coreStatus={{ label: 'Core 未连接', tone: 'muted' }}
      onChangeSection={change}
      onClose={vi.fn()}
      onNotify={vi.fn()}
      onWithdrawNotice={vi.fn()}
      section="shortcuts"
      security={{} as ComponentProps<typeof SettingsView>['security']}
    />,
  );

  await userEvent.click(screen.getByRole('button', { name: '快捷键' }));
  // Already on shortcuts so onChangeSection isn't called; switch to search shortcut instead.
  const search = screen.getByRole('searchbox');
  expect(document.activeElement).not.toBe(search);
  window.dispatchEvent(
    new KeyboardEvent('keydown', { key: 'f', code: 'KeyF', ctrlKey: true, cancelable: true }),
  );
  expect(document.activeElement).toBe(search);
});
