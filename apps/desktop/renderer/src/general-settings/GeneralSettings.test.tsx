import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { UiSettings } from '@aura/contracts/generated';
import pinText from '../../../../../runtimes/powershell.json?raw';
import type { ComponentProps } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { BUNDLED_POWERSHELL } from './bundled-shells';
import { GeneralSettings } from './GeneralSettings';
import { resetUiSettingsForTests } from '../ui-settings-store';

let revision = 4;
const update = vi.fn();

beforeEach(() => {
  resetUiSettingsForTests();
  revision = 4;
  update
    .mockReset()
    .mockImplementation(({ settings }: { expected_revision: number; settings: UiSettings }) =>
      Promise.resolve({ ok: true, value: { revision: ++revision, settings, issue: null } }),
    );
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        getUiSettings: vi.fn().mockResolvedValue({
          ok: true,
          value: {
            revision: 4,
            settings: { show_debug_information: false, default_terminal: 'power_shell' },
            issue: null,
          },
        }),
        updateUiSettings: update,
        git: {
          runtime: vi.fn().mockResolvedValue({
            ok: true,
            value: {
              state: 'available',
              executable: 'C:\\Program Files\\Git\\mingw64\\bin\\git.exe',
              version: 'git version 2.47.1',
              message: '本机 Git 可用',
              next_step: '更换或升级 Git 后可重新检测',
              installation_url: 'https://git-scm.com/download/win',
            },
          }),
          openInstallation: vi.fn(),
        },
      },
    },
  });
});
afterEach(cleanup);

const request = vi.fn();
const show = (host?: object) =>
  render(
    <GeneralSettings
      coreReady={false}
      onNotify={vi.fn()}
      security={
        {
          host,
          quarantine: [{}, {}],
          requestHostPreparation: request,
        } as unknown as ComponentProps<typeof GeneralSettings>['security']
      }
    />,
  );

test('the page shows the local Git and the shells Aura runs', async () => {
  show();
  expect(screen.getByRole('heading', { level: 2, name: '通用' })).toBeTruthy();
  const programs = within(screen.getByRole('region', { name: '运行环境' }));
  // The version is on the line; where that Git is shows beside the pointer.
  expect((await programs.findByText('2.47.1')).title).toBe(
    'C:\\Program Files\\Git\\mingw64\\bin\\git.exe',
  );
  // An available Git needs no next step.
  expect(programs.queryByText('更换或升级 Git 后可重新检测')).toBeNull();
  expect(programs.getByText(`${BUNDLED_POWERSHELL.version} · 随 Aura 安装`)).toBeTruthy();
  expect(programs.getByText('Windows 自带')).toBeTruthy();
});

test('the isolation facts are read as states, with the three changes to Windows beside them', async () => {
  show({
    active_operation: null,
    summary: {
      appcontainer_available: true,
      nested_jobs_available: false,
      system_drive_compatibility_ready: true,
      nul_compatibility_ready: false,
    },
  });
  const tile = screen.getByRole('region', { name: '隔离' });
  expect([...tile.querySelectorAll('.setting-row')].map((row) => row.textContent)).toEqual([
    '应用容器可用',
    '进程组限制不可用',
    '兼容环境未完成',
    '隔离的下载2 个',
  ]);
  for (const [name, action] of [
    ['配置兼容环境', 'prepare'],
    ['修复兼容环境', 'repair'],
    ['移除 Aura 配置', 'remove'],
  ] as const) {
    await userEvent.click(within(tile).getByRole('button', { name }));
    expect(request).toHaveBeenLastCalledWith(action);
  }
});

test('the PowerShell version shown is the one Aura pins and verifies at start', () => {
  const pin = JSON.parse(pinText) as { version: string; architecture: string };
  expect(BUNDLED_POWERSHELL).toEqual({ version: pin.version, architecture: pin.architecture });
});

// The terminal a terminal tab opens and whether the session shows its
// debugging information are chosen here, and saved at the revision the page showed.
test('the default terminal and the debugging information are chosen on this page', async () => {
  const user = userEvent.setup();
  show();
  const terminal = await screen.findByRole('radiogroup', { name: '默认终端' });
  await within(terminal).findByRole('radio', { name: 'PowerShell 7', checked: true });
  await user.click(within(terminal).getByRole('radio', { name: 'CMD' }));
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 4,
    settings: { show_debug_information: false, default_terminal: 'cmd' },
  });
  const debug = screen.getByRole('switch', { name: '显示调试信息' });
  expect(debug.getAttribute('aria-checked')).toBe('false');
  await user.click(debug);
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 5,
    settings: { show_debug_information: true, default_terminal: 'cmd' },
  });
  await vi.waitFor(() => expect(debug.getAttribute('aria-checked')).toBe('true'));
});

// The sea behind an empty conversation: Windows' animation effects decide unless 开启 or 关闭
// is chosen.
test('背景动画 under 外观 follows the system until 开启 or 关闭 is chosen', async () => {
  const user = userEvent.setup();
  show();
  const looks = screen.getByRole('region', { name: '外观' });
  const motion = within(looks).getByRole('radiogroup', { name: '背景动画' });
  await within(motion).findByRole('radio', { name: '跟随系统', checked: true });
  await user.click(within(motion).getByRole('radio', { name: '开启' }));
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 4,
    settings: {
      show_debug_information: false,
      default_terminal: 'power_shell',
      background_motion: 'on',
    },
  });
  await within(motion).findByRole('radio', { name: '开启', checked: true });
  await user.click(within(motion).getByRole('radio', { name: '关闭' }));
  expect(update).toHaveBeenLastCalledWith({
    expected_revision: 5,
    settings: {
      show_debug_information: false,
      default_terminal: 'power_shell',
      background_motion: 'off',
    },
  });
});

test('interface settings that were not read say what cannot be changed, and read again from 重试', async () => {
  const read = window.aura.v1.getUiSettings as unknown as ReturnType<typeof vi.fn>;
  read.mockResolvedValueOnce({
    ok: false,
    error: { code: 'ipc.request_timeout', message: 'Core request timed out' },
  });
  show();
  const alert = (await screen.findByText(/界面设置没有读到/u)).closest('p') as HTMLElement;
  expect(alert.textContent).toBe(
    '界面设置没有读到（Aura Core 没有及时回复），终端、主题和调试选项暂时不能改；请点“重试”。重试',
  );
  await userEvent.click(within(alert).getByRole('button', { name: '重试' }));
  await vi.waitFor(() => expect(screen.queryByText(/界面设置没有读到/u)).toBeNull());
});

test('high frame rate switch locks while updateUiSettings is pending', async () => {
  let resolveSave!: (reply: unknown) => void;
  update.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        resolveSave = resolve;
      }),
  );
  show();
  const hfr = await screen.findByRole<HTMLButtonElement>('switch', { name: '高帧模式' });
  await vi.waitFor(() => expect(hfr.disabled).toBe(false));
  const { fireEvent } = await import('@testing-library/react');
  fireEvent.click(hfr);
  fireEvent.click(hfr);
  fireEvent.click(hfr);
  expect(hfr.disabled).toBe(true);
  expect(update).toHaveBeenCalledTimes(1);
  resolveSave({
    ok: true,
    value: {
      revision: 5,
      settings: {
        show_debug_information: false,
        default_terminal: 'power_shell',
        high_frame_rate: false,
      },
      issue: null,
    },
  });
  await vi.waitFor(() => expect(hfr.disabled).toBe(false));
  expect(hfr.getAttribute('aria-checked')).toBe('false');
});
