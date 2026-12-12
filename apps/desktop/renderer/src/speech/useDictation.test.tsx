import { useRef, useState } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { useDictation } from './useDictation';
import { record } from './capture';
vi.mock('./capture', () => ({ record: vi.fn() }));
function Demo() {
  const [text, setText] = useState('保留');
  const ref = useRef<HTMLTextAreaElement>(null);
  const voice = useDictation(ref, text, setText, false, undefined);
  return (
    <>
      <textarea ref={ref} value={voice.draft} onChange={(e) => voice.setDraft(e.target.value)} />
      {voice.button}
      {voice.bar}
      {voice.controls}
    </>
  );
}
function setup(online: boolean) {
  const speech = {
    prepare: vi.fn(async () => ({
      ok: true,
      value: {
        id: 'test',
        clean: true,
        provider: online ? 'online' : 'local',
        destination: online ? 'voice.example' : '',
      },
    })),
    cancel: vi.fn(),
    transcribe: vi.fn(async () => ({ ok: true, value: '嗯，检查 Aura。' })),
  };
  vi.stubGlobal('aura', { v1: { speech } });
  vi.mocked(record).mockResolvedValue(async () => new Int16Array(6400));
  render(<Demo />);
  const input = screen.getByRole('textbox') as HTMLTextAreaElement;
  input.setSelectionRange(2, 2);
  fireEvent.click(screen.getByRole('button', { name: '语音输入' }));
  return { input, speech };
}
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});
test('online starts on the microphone click and a cleaned draft is reversible', async () => {
  const { input } = setup(true);
  expect(screen.queryByText('开始在线录音')).toBeNull();
  fireEvent.click(await screen.findByRole('button', { name: '结束录音并转写' }));
  const undo = await screen.findByRole('button', { name: '恢复原文' });
  expect(record).toHaveBeenCalledTimes(1);
  expect(input.value).toBe('保留检查 Aura。');
  fireEvent.click(undo);
  expect(input.value).toBe('保留嗯，检查 Aura。');
});
test('cancelling offline capture keeps edits and releases the recording without upload', async () => {
  const { input, speech } = setup(false);
  const cancel = await screen.findByRole('button', { name: '取消录音' });
  await waitFor(() => expect(record).toHaveBeenCalled());
  fireEvent.change(input, { target: { value: '新草稿' } });
  fireEvent.click(cancel);
  expect(vi.mocked(record).mock.calls[0]![0].aborted).toBe(true);
  expect(speech.transcribe).not.toHaveBeenCalled();
  expect(input.value).toBe('新草稿');
});
test('a failed last request preserves prior text and never dispatches a partial message', async () => {
  const { input, speech } = setup(true);
  await screen.findByRole('button', { name: '结束录音并转写' });
  const push = vi.mocked(record).mock.calls[0]![2];
  act(() => {
    for (let i = 0; i < 56; i++) push(new Int16Array(640).fill(i < 37 ? 2800 : 0));
  });
  await waitFor(() => expect(input.value).toBe('保留检查 Aura。'));
  act(() => push(new Int16Array(6400).fill(2100)));
  speech.transcribe.mockRejectedValueOnce(new Error('转写失败'));
  fireEvent.click(screen.getByRole('button', { name: '结束录音并转写' }));
  expect((await screen.findByRole('alert')).textContent).toContain('转写失败');
  expect(input.value).toBe('保留检查 Aura。');
});
test('cancelling an online request keeps corrections and ignores a late result', async () => {
  const { input, speech } = setup(true);
  await screen.findByRole('button', { name: '结束录音并转写' });
  let done!: (s: { ok: boolean; value: string }) => void;
  speech.transcribe.mockReturnValueOnce(
    new Promise((resolve) => {
      done = resolve;
    }),
  );
  const push = vi.mocked(record).mock.calls[0]![2];
  act(() => {
    for (let i = 0; i < 56; i++) push(new Int16Array(640).fill(i < 37 ? 2800 : 0));
  });
  fireEvent.change(input, { target: { value: '保留修改' } });
  fireEvent.click(screen.getByRole('button', { name: '取消录音' }));
  await act(async () => done({ ok: true, value: '旧结果' }));
  expect(input.value).toBe('保留修改');
  expect(speech.cancel).toHaveBeenCalledOnce();
});
