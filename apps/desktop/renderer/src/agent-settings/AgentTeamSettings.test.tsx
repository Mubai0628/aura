import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  AgentTeamLimits,
  AgentTeamPermissions,
  AgentTeamSettingsView,
} from '@aura/contracts/generated';

import { AgentTeamSettings } from './AgentTeamSettings';

const DEFAULTS: AgentTeamLimits = {
  max_running: 3,
  token_budget: null,
  minutes_per_task: 120,
  cpu_percent: 75,
};
const PERMISSIONS: AgentTeamPermissions = {
  worktree_mode: 'workspace_read_write',
  shared_mode: 'read_only',
  allow_deletions: false,
  allow_outside_writes: false,
  allow_downloads: false,
  main_agent_approves: false,
};
let current: AgentTeamSettingsView;
const ok = <T,>(value: T) => ({ ok: true as const, value });
const refusal = (message: string) => ({
  ok: false as const,
  error: { code: 'domain_error', message, retryable: false },
});
const api = {
  readAgentTeamSettings: vi.fn(async () => ok(current)),
  setAgentTeamSettings: vi.fn(
    async (request: {
      limits: AgentTeamLimits;
      enabled?: boolean;
      permissions?: AgentTeamPermissions;
      expected_revision: number;
    }): Promise<ReturnType<typeof ok<AgentTeamSettingsView>> | ReturnType<typeof refusal>> => {
      if (request.expected_revision !== current.revision)
        return refusal(
          'agents.limits_changed: 多 Agent 的设置刚被改过，这次没有保存，请在最新的设置上再改。',
        );
      current = {
        ...current,
        limits: request.limits,
        enabled: request.enabled ?? current.enabled,
        permissions: request.permissions ?? current.permissions,
        revision: current.revision + 1,
      };
      return ok(current);
    },
  ),
};

beforeEach(() => {
  current = {
    enabled: true,
    limits: DEFAULTS,
    defaults: DEFAULTS,
    minimum: { max_running: 0, token_budget: 100_000, minutes_per_task: 5, cpu_percent: 10 },
    maximum: {
      max_running: 8,
      token_budget: 100_000_000,
      minutes_per_task: 480,
      cpu_percent: 100,
    },
    permissions: PERMISSIONS,
    permission_defaults: PERMISSIONS,
    revision: 0,
  };
  Object.values(api).forEach((mock) => mock.mockClear());
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: api } });
});
afterEach(cleanup);

const field = async (name: string) => {
  const input = await screen.findByRole('spinbutton', { name });
  await waitFor(() => expect(input).not.toHaveProperty('value', ''));
  return input;
};
const unlimited = () => screen.findByRole('button', { name: 'token 不限' });
const mode = (group: string, name: string) =>
  within(screen.getByRole('radiogroup', { name: group })).getByRole('radio', { name });
const type = async (user: ReturnType<typeof userEvent.setup>, input: HTMLElement, text: string) => {
  await user.clear(input);
  await user.type(input, text);
};

describe('设置 → 多 Agent', () => {
  it('shows the limits and saves a changed one over the revision it read', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    const running = await field('同时运行');
    expect(running).toHaveProperty('value', '3');
    // By default the tokens are not limited: no number, and 不限 pressed.
    const tokens = screen.getByRole('spinbutton', { name: '每个的 token' });
    expect(tokens).toHaveProperty('value', '');
    expect(tokens).toHaveProperty('disabled', true);
    expect((await unlimited()).getAttribute('aria-pressed')).toBe('true');
    expect(await field('每个任务用时')).toHaveProperty('value', '120');
    expect(await field('命令合计 CPU')).toHaveProperty('value', '75');
    expect(screen.queryByRole('button', { name: '恢复默认上限' })).toBeNull();
    await type(user, running, '5{Enter}');
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenCalledWith({
        limits: { ...DEFAULTS, max_running: 5 },
        expected_revision: 0,
      }),
    );
    expect(await screen.findByRole('button', { name: '恢复默认上限' })).toBeTruthy();
  });

  it('accepts no sub-agents at all without turning off collaboration', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    await type(user, await field('同时运行'), '0');
    await user.tab();
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenCalledWith({
        limits: { ...DEFAULTS, max_running: 0 },
        expected_revision: 0,
      }),
    );
    expect(current.enabled).toBe(true);
  });

  it('does not repeat an unconfirmed write until the user rereads', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    const running = await field('同时运行');
    api.setAgentTeamSettings.mockRejectedValueOnce(new Error('transport lost after send'));
    await type(user, running, '5{Enter}');
    expect((await screen.findByRole('alert')).textContent).toContain('尚未确认');
    expect(running).toHaveProperty('disabled', true);
    expect(screen.getByRole('switch', { name: '下载' })).toHaveProperty('disabled', true);
    current = { ...current, limits: { ...DEFAULTS, max_running: 5 }, revision: 1 };
    await user.click(screen.getByRole('button', { name: '重新读取' }));
    await waitFor(() => expect(running).toHaveProperty('disabled', false));
    expect(running).toHaveProperty('value', '5');
    expect(api.setAgentTeamSettings).toHaveBeenCalledTimes(1);
  });

  it('limits the tokens, to the last one, once 不限 is off; on again takes the limit away', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    await field('同时运行');
    const tokens = screen.getByRole('spinbutton', { name: '每个的 token' });
    await user.click(await unlimited());
    expect(tokens).toHaveProperty('disabled', false);
    expect(api.setAgentTeamSettings).not.toHaveBeenCalled();
    await user.type(tokens, '675.7756{Enter}');
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: { ...DEFAULTS, token_budget: 6_757_756 },
        expected_revision: 0,
      }),
    );
    await waitFor(() => expect(tokens).toHaveProperty('value', '675.7756'));
    await user.click(await unlimited());
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: { ...DEFAULTS, token_budget: null },
        expected_revision: 1,
      }),
    );
    await waitFor(() => expect(tokens).toHaveProperty('value', ''));
    expect((await unlimited()).getAttribute('aria-pressed')).toBe('true');
  });

  it('keeps a number outside the range from being saved and names the range', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    const minutes = await field('每个任务用时');
    await type(user, minutes, '1{Enter}');
    expect(minutes.getAttribute('aria-invalid')).toBe('true');
    expect(minutes.title).toBe('请输入 5 到 480');
    expect(api.setAgentTeamSettings).not.toHaveBeenCalled();
  });

  it('goes back to the default limits in one click', async () => {
    current = { ...current, limits: { ...DEFAULTS, cpu_percent: 40 }, revision: 2 };
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    await user.click(await screen.findByRole('button', { name: '恢复默认上限' }));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenCalledWith({
        limits: DEFAULTS,
        expected_revision: 2,
      }),
    );
    expect(await field('命令合计 CPU')).toHaveProperty('value', '75');
    await waitFor(() => expect(screen.queryByRole('button', { name: '恢复默认上限' })).toBeNull());
  });

  it('changed elsewhere, it says the save did not go in and keeps the other limits saved now', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    const running = await field('同时运行');
    current = { ...current, limits: { ...DEFAULTS, cpu_percent: 50 }, revision: 1 };
    await type(user, running, '4{Enter}');
    expect((await screen.findByRole('alert')).textContent).toContain('这次没有保存');
    expect(await field('命令合计 CPU')).toHaveProperty('value', '50');
    // What was typed stays marked, and goes over the settings read now when asked again.
    expect(running).toHaveProperty('value', '4');
    await waitFor(() => expect(running).toHaveProperty('disabled', false));
    await user.click(running);
    await user.keyboard('{Enter}');
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: { ...DEFAULTS, cpu_percent: 50, max_running: 4 },
        expected_revision: 1,
      }),
    );
  });

  it('saves a preset and the approval switch at once', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    await field('同时运行');
    await user.click(screen.getByRole('switch', { name: '命令删除文件' }));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: DEFAULTS,
        permissions: { ...PERMISSIONS, allow_deletions: true },
        expected_revision: 0,
      }),
    );
    await screen.findByRole('switch', { name: '命令删除文件', checked: true });
    await user.click(screen.getByRole('switch', { name: '主 Agent 代批' }));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: DEFAULTS,
        permissions: { ...PERMISSIONS, allow_deletions: true, main_agent_approves: true },
        expected_revision: 1,
      }),
    );
  });

  it('asks before a default of 完全访问 and saves it only once confirmed', async () => {
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    await field('同时运行');
    await user.click(mode('有工作副本', '完全'));
    await user.click(await screen.findByRole('button', { name: '取消' }));
    expect(api.setAgentTeamSettings).not.toHaveBeenCalled();
    expect(mode('有工作副本', '读写').getAttribute('aria-checked')).toBe('true');
    await user.click(mode('有工作副本', '完全'));
    await user.click(await screen.findByRole('button', { name: '启用完全访问' }));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: DEFAULTS,
        permissions: { ...PERMISSIONS, worktree_mode: 'full_access' },
        expected_revision: 0,
      }),
    );
    await waitFor(() =>
      expect(mode('有工作副本', '完全').getAttribute('aria-checked')).toBe('true'),
    );
    // Another mode is saved without asking; the defaults come back in one click.
    await user.click(mode('共用工作区', '读写'));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: DEFAULTS,
        permissions: {
          ...PERMISSIONS,
          worktree_mode: 'full_access',
          shared_mode: 'workspace_read_write',
        },
        expected_revision: 1,
      }),
    );
    await user.click(await screen.findByRole('button', { name: '恢复默认权限' }));
    await waitFor(() =>
      expect(api.setAgentTeamSettings).toHaveBeenLastCalledWith({
        limits: DEFAULTS,
        permissions: PERMISSIONS,
        expected_revision: 2,
      }),
    );
    await waitFor(() => expect(screen.queryByRole('button', { name: '恢复默认权限' })).toBeNull());
  });

  it('says it could not read the settings and reads them again', async () => {
    api.readAgentTeamSettings.mockRejectedValueOnce(new Error('pipe closed'));
    const user = userEvent.setup();
    render(<AgentTeamSettings coreReady />);
    expect((await screen.findByRole('alert')).textContent).toContain('读不到多 Agent 的设置');
    await user.click(screen.getByRole('button', { name: '重新读取' }));
    expect(await field('同时运行')).toHaveProperty('value', '3');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('waits for Core', () => {
    render(<AgentTeamSettings coreReady={false} />);
    expect(screen.getByText('Aura Core 还没有就绪，现在不能修改。')).toBeTruthy();
  });
});
