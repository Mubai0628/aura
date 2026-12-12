import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { ComponentProps } from 'react';
import { SettingsView } from './SettingsView';
vi.mock('./ModelSettings', () => ({ ModelSettings: () => null }));
vi.mock('./ToolSettings', () => ({ ToolSettings: () => null }));
vi.mock('./settings-recovery/ConfigRecoveryPanel', () => ({ ConfigRecoveryPanel: () => null }));
vi.mock('./ProjectionCompatibilityNotice', () => ({ ProjectionCompatibilityNotice: () => null }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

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
  for (const words of ['PowerShell', 'git', '沙箱', '高帧', '语音识别', '麦克风']) {
    await userEvent.clear(search);
    await userEvent.type(search, words);
    expect(navigation()).toEqual(['通用']);
  }
});
test('leaving changed personal instructions can stay, discard, or save before changing pages', async () => {
  const change = vi.fn(),
    close = vi.fn();
  const invoke = vi
    .fn()
    .mockResolvedValue({ ok: true, value: { content: 'draft', can_edit: true, hash: null } });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(
    <SettingsView
      coreReady
      coreStatus={{ label: 'ready', tone: 'muted' }}
      onChangeSection={change}
      onClose={close}
      onNotify={vi.fn()}
      onWithdrawNotice={vi.fn()}
      section="personal-instructions"
      security={{} as ComponentProps<typeof SettingsView>['security']}
    />,
  );
  const input = await screen.findByDisplayValue('draft');
  const click = (name: string) => userEvent.click(screen.getByRole('button', { name }));
  fireEvent.change(input, { target: { value: 'draft + edits' } });
  await click('模型');
  expect(change).not.toHaveBeenCalled();
  await click('继续编辑');
  expect(screen.getByDisplayValue('draft + edits')).toBeTruthy();
  await click('返回会话');
  await click('舍弃');
  expect(close).toHaveBeenCalledTimes(1);
  invoke.mockResolvedValueOnce({ ok: false, error: { code: 'failed', message: '无法保存' } });
  await click('通用');
  await click('保存并离开');
  await screen.findByText('无法保存');
  expect(change).not.toHaveBeenCalled();
  await click('通用');
  await click('保存并离开');
  await waitFor(() => expect(change).toHaveBeenCalledWith('general'));
  expect(invoke).toHaveBeenCalledWith(
    'memory.instructions.save',
    expect.objectContaining({ content: 'draft + edits' }),
  );
});
