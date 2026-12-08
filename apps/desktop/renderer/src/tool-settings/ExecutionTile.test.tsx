import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { ExecutionTile } from './ExecutionTile';
import { useAgentConfiguration } from './useAgentConfiguration';

const view = {
  revision: '7',
  max_dynamic_tool_schemas: 50,
  max_concurrent_tool_calls: 4,
  default_timeout_ms: 120_000,
  max_retries: 3,
  fixed_tool_ids: ['read'],
  tools: [],
};
const configure = vi.fn();
beforeEach(() => {
  configure.mockReset().mockImplementation(async (input) => ({
    ok: true,
    value: { ...view, ...input, revision: '8' },
  }));
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        readAgentToolSettings: vi.fn().mockResolvedValue({ ok: true, value: view }),
        configureAgentTools: configure,
      },
    },
  });
});
afterEach(cleanup);

function Harness() {
  return <ExecutionTile configuration={useAgentConfiguration()} />;
}

const field = async (name: string) => {
  const input = (await screen.findByRole('spinbutton', { name })) as HTMLInputElement;
  await waitFor(() => expect(input.disabled).toBe(false));
  return input;
};
const type = (input: HTMLInputElement, value: string) => {
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
};

test('a number is saved when its field is left, under the read revision', async () => {
  render(<Harness />);
  const calls = await field('同时调用');
  expect(calls.value).toBe('4');
  type(calls, '8');
  await waitFor(() =>
    expect(configure).toHaveBeenCalledWith({
      expected_revision: '7',
      fixed_tool_ids: ['read'],
      max_dynamic_tool_schemas: 50,
      max_concurrent_tool_calls: 8,
      default_timeout_ms: 120_000,
      max_retries: 3,
      use_recommended_fixed_tool_ids: false,
    }),
  );
});

test('the time limit is typed in seconds; one out of range is marked and not sent', async () => {
  render(<Harness />);
  const limit = await field('默认时限');
  expect(limit.value).toBe('120');
  type(limit, '0');
  expect(limit.getAttribute('aria-invalid')).toBe('true');
  expect(configure).not.toHaveBeenCalled();
  type(limit, '90');
  await waitFor(() =>
    expect(configure).toHaveBeenCalledWith(expect.objectContaining({ default_timeout_ms: 90_000 })),
  );
});

test('a number Core refuses stays as typed, with the field named', async () => {
  configure.mockResolvedValue({
    ok: false,
    error: { message: 'tools.invalid_setting:max_concurrent_tool_calls' },
  });
  render(<Harness />);
  const calls = await field('同时调用');
  type(calls, '12');
  expect((await screen.findByRole('alert')).textContent).toBe(
    '执行设置没有保存（「同时调用」超出允许范围），仍按原来的执行。请检查后再保存。',
  );
  expect(calls.value).toBe('12');
  expect(calls.getAttribute('aria-invalid')).toBe('true');
});

test('settings changed elsewhere are read again, and the typed number is kept', async () => {
  configure.mockResolvedValue({
    ok: false,
    error: { message: 'tools.configuration_revision_conflict' },
  });
  render(<Harness />);
  const retries = await field('最大重试');
  type(retries, '0');
  expect((await screen.findByRole('alert')).textContent).toBe(
    '执行设置没有保存（设置刚在别处被改过），仍按原来的执行。请核对后再改。',
  );
  expect(retries.value).toBe('0');
  expect(window.aura.v1.readAgentToolSettings).toHaveBeenCalledTimes(2);
});
