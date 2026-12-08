import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { PluginView, UiSettings } from '@aura/contracts/generated';
import type { ComponentProps } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

import { GeneralSettings } from './GeneralSettings';
import { ThemeChoice } from './ThemeChoice';
import { resetUiSettingsForTests } from '../ui-settings-store';

// 设置 → 通用 → 外观: Aura's own theme or the theme of a ready plugin. A theme that cannot be
// used now stays shown as chosen, and the window shows Aura's own meanwhile.

const view = (name: string, extra: Partial<PluginView> = {}): PluginView => ({
  name,
  version: '1.0.0',
  description: null,
  author: null,
  homepage: null,
  layout: 'aura',
  state: 'ready',
  enabled: true,
  path: `C:\\Aura\\plugins\\packages\\${name}`,
  fingerprint: null,
  trusted_fingerprint: null,
  limits: { memory_mb: 2048, processes: 64 },
  counts: { skills: 0, commands: 0, servers: 0, hooks: 0 },
  problems: [],
  warnings: [],
  unsupported: [],
  pending_update: null,
  file_count: 2,
  bytes: 100,
  ...extra,
});

const listPlugins = vi.fn();
const update = vi.fn();

beforeEach(() => {
  resetUiSettingsForTests();
  listPlugins.mockReset().mockResolvedValue({
    ok: true,
    value: {
      revision: 3,
      plugins: [
        view('night', { theme: '夜间' }),
        view('draft', { theme: '草稿', state: 'not_trusted' }),
        view('plain'),
      ],
      library: 'C:\\Aura\\plugins\\packages',
      issue: null,
    },
  });
  update
    .mockReset()
    .mockImplementation(({ settings }: { expected_revision: number; settings: UiSettings }) =>
      Promise.resolve({ ok: true, value: { revision: 5, settings, issue: null } }),
    );
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        listPlugins,
        getUiSettings: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            revision: 4,
            settings: { show_debug_information: false, default_terminal: 'power_shell' },
            issue: null,
          },
        }),
        updateUiSettings: update,
        git: { runtime: vi.fn(() => new Promise(() => undefined)), openInstallation: vi.fn() },
      },
    },
  });
});
afterEach(cleanup);

const security = { host: undefined, quarantine: [] } as unknown as ComponentProps<
  typeof GeneralSettings
>['security'];
const themes = () => screen.getByRole<HTMLSelectElement>('combobox', { name: '主题' });
const offered = () => [...themes().options].map((option) => option.text);
const chosen = () => themes().selectedOptions[0]?.text;

test("the window's theme is Aura's own or a ready plugin's, saved with the other choices", async () => {
  const user = userEvent.setup();
  render(<GeneralSettings coreReady={false} security={security} onNotify={vi.fn()} />);
  // A plugin not trusted yet, or without a theme, is not offered.
  await vi.waitFor(() => expect(offered()).toEqual(['Aura 默认', '夜间']));
  await vi.waitFor(() => expect(themes().disabled).toBe(false));
  expect(chosen()).toBe('Aura 默认');
  await user.selectOptions(themes(), '夜间');
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 4,
    settings: {
      show_debug_information: false,
      default_terminal: 'power_shell',
      plugin_theme: 'night',
    },
  });
  await vi.waitFor(() => expect(chosen()).toBe('夜间'));
  await user.selectOptions(themes(), 'Aura 默认');
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 5,
    settings: {
      show_debug_information: false,
      default_terminal: 'power_shell',
      plugin_theme: null,
    },
  });
});

test('a chosen theme that cannot be used now stays shown as chosen', async () => {
  const onChoose = vi.fn();
  const { rerender } = render(<ThemeChoice chosen="gone" disabled={false} onChoose={onChoose} />);
  // Before the plugins are read, it is shown by its name.
  expect(offered()).toEqual(['Aura 默认', 'gone']);
  expect(chosen()).toBe('gone');
  await vi.waitFor(() => expect(offered()).toEqual(['Aura 默认', '夜间', 'gone（现在不能用）']));
  expect(chosen()).toBe('gone（现在不能用）');
  rerender(<ThemeChoice chosen="night" disabled onChoose={onChoose} />);
  expect(offered()).toEqual(['Aura 默认', '夜间']);
  expect(chosen()).toBe('夜间');
  expect(themes().disabled).toBe(true);
});
