import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import {
  OUTCOME_RECOVERY_QUERY_WITHOUT_REPLAY,
  REQUEST_TIMEOUT_CODE,
} from '../../../shared/ipc-request-failure';
import { ExecutionTile } from './ExecutionTile';
import { ToolList } from './ToolList';
import { useAgentConfiguration } from './useAgentConfiguration';
import { useToolChoice } from './useToolChoice';

const view = {
  revision: '4',
  max_dynamic_tool_schemas: 50,
  max_concurrent_tool_calls: 4,
  default_timeout_ms: 120_000,
  max_retries: 3,
  fixed_tool_ids: ['read'],
  tools: [
    {
      tool_id: 'read',
      name: 'fs.read',
      description: '读取文件',
      source: 'builtin',
      required: false,
      available: true,
    },
    {
      tool_id: 'list',
      name: 'fs.list',
      description: '列出目录',
      source: 'builtin',
      required: false,
      available: true,
    },
    {
      tool_id: 'load',
      name: 'tools.load',
      description: '管理动态工具',
      source: 'builtin',
      required: true,
      available: true,
    },
  ],
};
const configure = vi.fn();

/** The page's own wiring: one shared snapshot, the switches and another card that saves to it. */
function Harness() {
  const configuration = useAgentConfiguration();
  const choice = useToolChoice(configuration);
  return (
    <>
      <button type="button" onClick={choice.restore}>
        恢复
      </button>
      {choice.error ? <p role="alert">{choice.error}</p> : null}
      <ExecutionTile configuration={configuration} />
      {configuration.view ? (
        <ToolList
          disabled={choice.restoring}
          fixed={choice.fixed}
          tools={configuration.view.tools}
          onToggle={choice.toggle}
        />
      ) : null}
    </>
  );
}

const tool = (name: string) => screen.findByRole('switch', { name: `${name} 默认加载` });
const on = async (name: string) => (await tool(name)).getAttribute('aria-checked');

let stored: typeof view;
beforeEach(() => {
  window.localStorage.clear();
  stored = view;
  configure.mockReset().mockImplementation(async (input) => {
    stored = { ...stored, ...input, revision: String(Number(stored.revision) + 1) };
    return { ok: true, value: stored };
  });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        readAgentToolSettings: vi.fn(async () => ({ ok: true, value: stored })),
        configureAgentTools: configure,
      },
    },
  });
});
afterEach(cleanup);

test('a switch saves the sorted selection at once and leaves the other settings alone', async () => {
  render(<Harness />);
  fireEvent.click(await tool('fs.list'));
  expect(await on('fs.list')).toBe('true');
  await waitFor(() =>
    expect(configure).toHaveBeenCalledWith({
      expected_revision: '4',
      fixed_tool_ids: ['list', 'read'],
      max_dynamic_tool_schemas: 50,
      max_concurrent_tool_calls: 4,
      default_timeout_ms: 120_000,
      max_retries: 3,
      use_recommended_fixed_tool_ids: false,
    }),
  );
});

test('switches pressed while one is being saved go with the next request', async () => {
  let answer: () => void = () => undefined;
  configure.mockImplementationOnce(
    (input) =>
      new Promise((resolve) => {
        answer = () => {
          stored = { ...stored, ...input, revision: '5' };
          resolve({ ok: true, value: stored });
        };
      }),
  );
  render(<Harness />);
  fireEvent.click(await tool('fs.list'));
  await waitFor(() => expect(configure).toHaveBeenCalledTimes(1));
  fireEvent.click(await tool('fs.read'));
  expect(await on('fs.read')).toBe('false');
  expect(configure).toHaveBeenCalledTimes(1);
  answer();
  await waitFor(() => expect(configure).toHaveBeenCalledTimes(2));
  expect(configure.mock.calls[1]?.[0]).toMatchObject({
    expected_revision: '5',
    fixed_tool_ids: ['list'],
  });
  await waitFor(async () => expect(await on('fs.read')).toBe('false'));
  expect(await on('fs.list')).toBe('true');
});

test('a refused switch is taken back with the reason, and is not sent again', async () => {
  configure.mockResolvedValue({
    ok: false,
    error: { message: 'tools.configuration_revision_conflict' },
  });
  render(<Harness />);
  fireEvent.click(await tool('fs.list'));
  expect((await screen.findByRole('alert')).textContent).toContain('revision_conflict');
  expect(await on('fs.list')).toBe('false');
  expect(configure).toHaveBeenCalledTimes(1);
});

test('an unconfirmed save shows what is stored instead of sending the switch again', async () => {
  configure.mockImplementation(async (input) => {
    stored = { ...stored, ...input, revision: '5' };
    return {
      error: {
        category: 'cancelled',
        code: REQUEST_TIMEOUT_CODE,
        correlation_id: 'cor_01ARZ3NDEKTSV4RRFFQ69G5FAV',
        details: {
          command_invocation_id: 'civ_01ARZ3NDEKTSV4RRFFQ69G5FAV',
          outcome_recovery: OUTCOME_RECOVERY_QUERY_WITHOUT_REPLAY,
        },
        message: 'Core request timed out: agent.tools.configure',
        retryable: false,
        terminal: 'cancelled',
      },
      ok: false,
    };
  });
  render(<Harness />);
  fireEvent.click(await tool('fs.list'));
  await screen.findByText(/保存结果未确认/);
  expect(await on('fs.list')).toBe('true');
  expect(configure).toHaveBeenCalledTimes(1);
});

test('the recommended selection is asked of Core, not assembled here', async () => {
  render(<Harness />);
  await tool('fs.list');
  fireEvent.click(screen.getByRole('button', { name: '恢复' }));
  await waitFor(() =>
    expect(configure).toHaveBeenCalledWith(
      expect.objectContaining({ use_recommended_fixed_tool_ids: true, fixed_tool_ids: [] }),
    ),
  );
});

test('a switch saved meanwhile keeps a number being typed in another card', async () => {
  render(<Harness />);
  await tool('fs.list');
  const calls = screen.getByRole('spinbutton', { name: '同时调用' }) as HTMLInputElement;
  fireEvent.change(calls, { target: { value: '8' } });
  fireEvent.click(await tool('fs.list'));
  await waitFor(() => expect(configure).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(calls.disabled).toBe(false));
  expect(calls.value).toBe('8');
});

test('tools stand under their family; a family narrows the list and stays chosen', async () => {
  const page = render(<Harness />);
  await tool('fs.list');
  expect(screen.getByRole('region', { name: '文件工具' })).toBeTruthy();
  expect(screen.getByRole('region', { name: '工具目录工具' })).toBeTruthy();
  const files = () => screen.getByRole('button', { name: '文件' });
  fireEvent.click(files());
  expect(screen.queryByRole('region', { name: '工具目录工具' })).toBeNull();
  page.unmount();
  render(<Harness />);
  await tool('fs.list');
  expect(files().getAttribute('aria-pressed')).toBe('true');
  expect(screen.queryByRole('region', { name: '工具目录工具' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '全部' }));
  expect(screen.getByRole('region', { name: '工具目录工具' })).toBeTruthy();
});

test('a tool every session needs has no switch, and a search finds one by its use', async () => {
  render(<Harness />);
  await tool('fs.list');
  expect(screen.queryByRole('switch', { name: 'tools.load 默认加载' })).toBeNull();
  expect(screen.getByText('把工具加入本会话，始终加载')).toBeTruthy();
  const search = screen.getByRole('searchbox', { name: '搜索工具' });
  fireEvent.change(search, { target: { value: '列出' } });
  expect(screen.getAllByRole('switch')).toHaveLength(1);
  fireEvent.change(search, { target: { value: '没有这样的' } });
  expect(screen.getByText('没有匹配的工具')).toBeTruthy();
});
