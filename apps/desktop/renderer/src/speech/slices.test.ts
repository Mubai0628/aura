import { expect, test, vi } from 'vitest';
import { transcriptionStream } from './slices';
import { MAX_SAMPLES } from '../../../shared/speech';
test('online waits for a phrase break, skips silence after text and never sends audio twice', async () => {
  let total = 0;
  const recognize = vi.fn(async (pcm: Int16Array) => {
    total += pcm.filter((v) => v !== 0).length;
    return 'complete';
  });
  const stream = transcriptionStream(new AbortController().signal, recognize, vi.fn(), vi.fn());
  for (let i = 0; i < 104; i++) stream.push(new Int16Array(640).fill(2000));
  expect(recognize).not.toHaveBeenCalled();
  for (let i = 0; i < 15; i++) stream.push(new Int16Array(640));
  expect(await stream.finish(new Int16Array(15))).toBe(true);
  expect(recognize).toHaveBeenCalledTimes(1);
  expect(total).toBe(104 * 640);
});
test('a short voiced tail at the limit comes through even when the first request was busy', async () => {
  const lengths: number[] = [];
  const stream = transcriptionStream(
    new AbortController().signal,
    async (pcm) => {
      lengths.push(pcm.length);
      return 'ok';
    },
    vi.fn(),
    vi.fn(),
  );
  stream.push(new Int16Array(MAX_SAMPLES - 400).fill(1500));
  await stream.finish(new Int16Array(400).fill(1200));
  expect(lengths).toEqual([MAX_SAMPLES - 400, 400]);
});
test('on-device recognition previews an unfinished sentence, then replaces it without breaking words', async () => {
  const accept = vi.fn();
  const local = vi.fn(async () => '预览');
  const stream = transcriptionStream(
    new AbortController().signal,
    async () => '完整句子',
    accept,
    vi.fn(),
    local,
  );
  for (let i = 0; i < 55; i++) stream.push(new Int16Array(640).fill(2500));
  await Promise.resolve();
  expect(accept).toHaveBeenCalledWith('预览', true);
  await stream.finish(new Int16Array(800).fill(500));
  expect(accept).toHaveBeenLastCalledWith('完整句子', false);
});
test('a typed correction during local re-recognition takes precedence over the model', async () => {
  const accept = vi.fn();
  let finish!: (s: string) => void;
  const wait = new Promise<string>((resolve) => {
    finish = resolve;
  });
  const full = vi.fn().mockReturnValueOnce(wait).mockResolvedValueOnce('尾音');
  const stream = transcriptionStream(
    new AbortController().signal,
    full,
    accept,
    vi.fn(),
    async () => '预览',
  );
  for (let i = 0; i < 55; i++) stream.push(new Int16Array(640).fill(2500));
  await new Promise((resolve) => setTimeout(resolve, 0));
  for (let i = 0; i < 21; i++) stream.push(new Int16Array(640));
  expect(full).toHaveBeenCalledOnce();
  stream.commitPreview();
  finish('已修改的词');
  expect(await stream.finish(new Int16Array())).toBe(true);
  expect(accept.mock.calls.map(([text]) => text)).toEqual(['预览', '尾音']);
});
