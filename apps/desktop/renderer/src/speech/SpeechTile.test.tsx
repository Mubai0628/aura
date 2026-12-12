import { afterEach, expect, test, vi } from 'vitest';
import { act, render, screen, waitFor, cleanup, fireEvent } from '@testing-library/react';
import { defaults, type SpeechSave } from '../../../shared/speech';
import { SpeechTile } from './SpeechTile';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
test('selecting DeepSeek shows the destination and key availability, with no URL or model to fill in', async () => {
  const status = {
    ok: true,
    value: {
      ...defaults,
      hasKey: false,
      hasDeepSeekKey: false,
      deepSeekEnvironment: true,
      installed: false,
      downloading: null,
    },
  };
  const save = vi.fn(async (next: SpeechSave) => ({
    ok: true,
    value: { ...status.value, provider: next.provider, service: next.service },
  }));
  vi.stubGlobal('aura', { v1: { speech: { status: vi.fn().mockResolvedValue(status), save } } });
  render(<SpeechTile />);
  await screen.findByRole('button', { name: '下载本地模型' });
  fireEvent.click(screen.getByRole('radio', { name: '在线' }));
  fireEvent.change(screen.getByLabelText('API 密钥'), { target: { value: 'other' } });
  fireEvent.click(screen.getByRole('radio', { name: 'DeepSeek' }));
  expect(screen.queryByLabelText('转写地址')).toBeNull();
  expect(screen.queryByLabelText('模型')).toBeNull();
  expect(screen.getByText(/api\.deepseek\.com/u)).toBeTruthy();
  expect(screen.getByText(/DEEPSEEK_API_KEY/u)).toBeTruthy();
  expect((screen.getByLabelText('API 密钥') as HTMLInputElement).value).toBe('');
  expect(screen.queryByRole('button', { name: '保存语音设置' })).toBeNull();
  expect(screen.queryByText('仅在确认在线录音后上传这段语音。')).toBeNull();
  await waitFor(() => expect(save).toHaveBeenCalled());
  expect(save).toHaveBeenCalledWith(
    expect.objectContaining({ provider: 'online', service: 'deepseek', key: '' }),
  );
});
test('a completed save cannot write an unfinished key or replace the ongoing edit', async () => {
  const value = {
    ...defaults,
    provider: 'online',
    service: 'deepseek',
    installed: true,
    downloading: null,
    hasDeepSeekKey: false,
    deepSeekEnvironment: true,
  };
  let complete!: () => void;
  const pending = new Promise<void>((done) => {
    complete = done;
  });
  const save = vi.fn(async (request: SpeechSave) => {
    await pending;
    return { ok: true, value: { ...value, clean: request.clean, hasDeepSeekKey: !!request.key } };
  });
  vi.stubGlobal('aura', { v1: { speech: { status: async () => ({ ok: true, value }), save } } });
  render(<SpeechTile />);
  const input = (await screen.findByLabelText('API 密钥')) as HTMLInputElement;
  fireEvent.click(screen.getByRole('switch', { name: /轻度整理口语/u }));
  expect(save).toHaveBeenCalledTimes(1);
  fireEvent.change(input, { target: { value: 'part' } });
  await act(async () => complete());
  expect(save).toHaveBeenCalledTimes(1);
  expect(input.value).toBe('part');
  fireEvent.change(input, { target: { value: 'part-complete' } });
  fireEvent.blur(input);
  await waitFor(() => expect(input.value).toBe(''));
  expect(save.mock.calls.map(([req]) => req.key)).toEqual(['', 'part-complete']);
});
test('a key submitted for a previous address cannot be queued for a new address while saving', async () => {
  const value = {
    ...defaults,
    provider: 'online',
    endpoint: 'https://a.example/asr',
    installed: false,
    downloading: null,
    hasKey: false,
  };
  let done!: () => void;
  const slow = new Promise<void>((resolve) => {
    done = resolve;
  });
  const save = vi.fn(async (request: SpeechSave) => {
    await slow;
    return { ok: true, value: { ...value, endpoint: request.endpoint, hasKey: true } };
  });
  vi.stubGlobal('aura', { v1: { speech: { status: async () => ({ ok: true, value }), save } } });
  render(<SpeechTile />);
  const key = await screen.findByLabelText('API 密钥');
  fireEvent.change(key, { target: { value: 'test-for-A' } });
  fireEvent.blur(key);
  const address = screen.getByLabelText('转写地址');
  fireEvent.change(address, { target: { value: 'https://b.example/asr' } });
  fireEvent.blur(address);
  await act(async () => done());
  expect(save.mock.calls.map(([req]) => [req.endpoint, req.key])).toEqual([
    ['https://a.example/asr', 'test-for-A'],
    ['https://b.example/asr', ''],
  ]);
});
