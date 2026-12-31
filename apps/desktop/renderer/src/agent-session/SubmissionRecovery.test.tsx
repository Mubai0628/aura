import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { SubmissionRecovery } from './SubmissionRecovery';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function setup(state: 'unaccepted' | 'reselect') {
  const pending = { state, token: 'cor_1', text: '原消息', attachment_count: 1 };
  const call = vi.fn().mockResolvedValueOnce({ ok: true, value: pending });
  vi.stubGlobal('aura', { v1: { resolveAgentSubmission: call } });
  const callbacks = {
    onChanged: vi.fn(),
    onAccepted: vi.fn(),
    acknowledge: vi.fn(),
    restore: vi.fn(),
  };
  const user = userEvent.setup();
  render(<SubmissionRecovery sessionId="ses_1" needsReview {...callbacks} />);
  return { call, user, ...callbacks };
}

test('a cold review waits for an explicit retry and uses only the selected entry', async () => {
  const { call, user, onAccepted, restore } = setup('unaccepted');
  const retry = await screen.findByRole('button', { name: '补交原消息' });
  expect(call).toHaveBeenCalledExactlyOnceWith({ session_id: 'ses_1', action: 'inspect' });
  call.mockResolvedValueOnce({ ok: true, value: { state: 'accepted' } });
  await user.click(retry);
  await waitFor(() => expect(onAccepted).toHaveBeenCalledExactlyOnceWith('原消息'));
  expect(call.mock.calls[1]?.[0]).toEqual({ session_id: 'ses_1', action: 'retry', token: 'cor_1' });
  expect(restore).not.toHaveBeenCalled();
});

test('an unavailable source can only go back to editing, never replay', async () => {
  const { call, user, restore, acknowledge } = setup('reselect');
  const edit = await screen.findByRole('button', { name: '返回编辑' });
  expect(screen.queryByRole('button', { name: '补交原消息' })).toBeNull();
  call.mockResolvedValueOnce({ ok: true, value: { state: 'none' } });
  await user.click(edit);
  expect(acknowledge).toHaveBeenCalledOnce();
  expect(restore).toHaveBeenCalledExactlyOnceWith('原消息');
});

test('a submission resolved in a different window is not inserted as an unsent draft', async () => {
  const { call, user, restore, onAccepted } = setup('unaccepted');
  const retry = await screen.findByRole('button', { name: '补交原消息' });
  call.mockResolvedValueOnce({ ok: true, value: { state: 'none' } });
  await user.click(retry);
  expect(restore).not.toHaveBeenCalled();
  expect(onAccepted).not.toHaveBeenCalled();
  expect(screen.queryByRole('button', { name: '补交原消息' })).toBeNull();
  expect(screen.getByRole('status').textContent).toContain('刷新会话');
});
