import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  ComputerControlSettings,
  ComputerControlSettingsSnapshot,
} from '@aura/contracts/generated';

import { ComputerSettings } from './ComputerSettings';

vi.mock('../agent-session/useDraftModelChoices', () => ({
  useDraftModelChoices: () => ({
    choices: [
      { id: 'mpr_01ARZ3NDEKTSV4RRFFQ69G5FA1', label: 'GPT', provider: 'OpenAI' },
      { id: 'mpr_01ARZ3NDEKTSV4RRFFQ69G5FA2', label: 'Flash', provider: 'DeepSeek' },
    ],
    loading: false,
  }),
}));

const NOTEPAD = { app_id: 'Microsoft.WindowsNotepad_8wekyb3d8bbwe!App', name: '记事本' };
const defaults: ComputerControlSettings = {
  enabled: false,
  always_allowed: [],
  added: [],
  paint_others: true,
  clipboard: false,
  system_keys: false,
  screenshot_long_edge: 1568,
  models: [],
};
let saved: ComputerControlSettingsSnapshot;
const settings = vi.fn(async () => ({ ok: true as const, value: saved }));
const updateSettings = vi.fn(
  async (request: { expected_revision: number; settings: ComputerControlSettings }) => {
    saved = { revision: request.expected_revision + 1, settings: request.settings };
    return { ok: true as const, value: saved };
  },
);
const sent = () => updateSettings.mock.calls.at(-1)?.[0];

/** The page once it shows what it read. */
async function shown() {
  render(<ComputerSettings coreReady />);
  await screen.findByRole('button', { name: '移除 记事本' });
}

beforeEach(() => {
  saved = { revision: 3, settings: { ...defaults, always_allowed: [NOTEPAD] } };
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { computer: { settings, updateSettings } } },
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('设置 → 高级功能', () => {
  it('chooses where new turns operate programs at the revision it read', async () => {
    await shown();
    const mode = within(screen.getByRole('radiogroup', { name: '操控方式' }));
    expect(mode.getAllByRole('radio').map((one) => one.textContent)).toEqual(['前台', '小窗']);
    expect(mode.getByRole('radio', { name: '前台', checked: true })).toBeTruthy();
    await userEvent.click(mode.getByRole('radio', { name: '小窗' }));
    expect(sent()).toEqual({
      expected_revision: 3,
      settings: { ...saved.settings, mode: 'child_session' },
    });
    expect(await mode.findByRole('radio', { name: '小窗', checked: true })).toBeTruthy();
  });

  it('saves the stop shortcut with the current settings revision', async () => {
    await shown();
    const keys = await screen.findByRole('textbox', { name: '停止快捷键' });
    expect(keys).toHaveProperty('value', 'Ctrl+Alt+Q');
    const user = userEvent.setup();
    await user.click(keys);
    // A key without Ctrl or Alt would stop the model while typing.
    await user.keyboard('{Shift>}q{/Shift}');
    expect(updateSettings).not.toHaveBeenCalled();
    await user.keyboard('{Control>}{Alt>}');
    expect(keys).toHaveProperty('value', 'Ctrl+Alt+');
    await user.keyboard('p{/Alt}{/Control}');
    expect(sent()).toEqual({
      expected_revision: 3,
      settings: { ...saved.settings, pip_stop_keys: 'Ctrl+Alt+P' },
    });
    expect(keys).toHaveProperty('value', 'Ctrl+Alt+P');
  });

  it('turns computer control on at the revision it read', async () => {
    await shown();
    const toggle = await screen.findByRole('switch', { name: '启用电脑操控' });
    await vi.waitFor(() => expect(toggle.hasAttribute('disabled')).toBe(false));
    await userEvent.click(toggle);
    expect(sent()).toEqual({
      expected_revision: 3,
      settings: { ...saved.settings, enabled: true },
    });
    expect(saved.settings.always_allowed).toEqual([NOTEPAD]);
  });

  it('shows the keys in force and why new ones were refused', async () => {
    updateSettings.mockResolvedValueOnce({
      ok: false,
      error: { code: 'computer_settings.invalid', message: 'Ctrl+C 是系统快捷键，不能用来停止' },
    } as never);
    await shown();
    const keys = await screen.findByRole('textbox', { name: '停止快捷键' });
    await userEvent.click(keys);
    await userEvent.keyboard('{Control>}c{/Control}');
    expect((await screen.findByRole('alert')).textContent).toContain('Ctrl+C 是系统快捷键');
    expect(keys).toHaveProperty('value', 'Ctrl+Alt+Q');
    expect(saved.settings.pip_stop_keys).toBeUndefined();
  });

  it('takes a program off the always-allowed list and adds one by its path', async () => {
    await shown();
    await userEvent.click(await screen.findByRole('button', { name: '移除 记事本' }));
    expect(sent()?.settings.always_allowed).toEqual([]);
    expect(await screen.findByText('无')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('程序路径'), '"C:\\Tools\\viewer.exe"');
    await userEvent.click(screen.getByRole('button', { name: '添加到手动添加的程序' }));
    expect(sent()?.settings.added).toEqual([{ path: 'C:\\Tools\\viewer.exe' }]);
    expect(await screen.findByText('viewer.exe')).toBeTruthy();
  });

  it('names the models that may use the tools, and none named is every model that takes images', async () => {
    await shown();
    const which = within(screen.getByRole('radiogroup', { name: '可用的模型' }));
    expect(which.getByRole('radio', { name: '能看图的', checked: true })).toBeTruthy();
    await userEvent.click(which.getByRole('radio', { name: '指定' }));
    expect(updateSettings).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole('checkbox', { name: /Flash/u }));
    expect(sent()?.settings.models).toEqual(['mpr_01ARZ3NDEKTSV4RRFFQ69G5FA2']);
    await userEvent.click(screen.getByRole('checkbox', { name: /Flash/u }));
    expect(sent()?.settings.models).toEqual([]);
    expect(await which.findByRole('radio', { name: '能看图的', checked: true })).toBeTruthy();
  });

  it('saves the screenshot size and the input switches', async () => {
    await shown();
    await userEvent.selectOptions(screen.getByRole('combobox', { name: '截图长边' }), '2560');
    expect(sent()?.settings.screenshot_long_edge).toBe(2560);
    await userEvent.click(screen.getByRole('switch', { name: '系统组合键' }));
    expect(sent()?.settings.system_keys).toBe(true);
  });

  it('reads the settings again when they changed elsewhere, and says so', async () => {
    updateSettings.mockResolvedValueOnce({
      ok: false,
      error: {
        code: 'computer_settings.stale',
        message: 'computer_settings.stale: 设置已在别处更改，请刷新后再改。',
      },
    } as never);
    await shown();
    const clipboard = await screen.findByRole('switch', { name: '剪贴板' });
    await vi.waitFor(() => expect(clipboard.hasAttribute('disabled')).toBe(false));
    await userEvent.click(clipboard);
    await vi.waitFor(() => expect(settings).toHaveBeenCalledTimes(2));
    expect((await screen.findByRole('alert')).textContent).toContain('设置已在别处更改');
  });
});

describe('电脑操控 before Core is ready', () => {
  it('says the page waits for Core', () => {
    render(<ComputerSettings coreReady={false} />);
    expect(screen.getByText('Core 尚未就绪，电脑操控设置暂不可用。')).toBeTruthy();
  });
});
