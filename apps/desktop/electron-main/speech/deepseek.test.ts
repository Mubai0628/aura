// @vitest-environment node
import { afterEach, test, vi, expect } from 'vitest';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { defaults, MAX_SAMPLES } from '../../shared/speech.js';
import { transcribeOnline } from './online.js';
import { SpeechSettings } from './settings.js';

const official = 'https://api.deepseek.com/v1/tools/asr';
const options = {
  ...defaults,
  provider: 'online' as const,
  service: 'deepseek' as const,
  endpoint: 'https://other.example/v1/audio/transcriptions',
  model: 'whisper-1',
};
const storage = {
  isEncryptionAvailable: () => true,
  encryptString: (text: string) => Buffer.from(text),
  decryptString: (b: Buffer) => b.toString(),
};
const temp: string[] = [];
async function create() {
  const dir = await mkdtemp(join(tmpdir(), 'aura-asr-'));
  temp.push(dir);
  return { store: new SpeechSettings(dir, storage), dir };
}
afterEach(async () => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  for (const dir of temp.splice(0)) await rm(dir, { recursive: true });
});

test('DeepSeek sends only the WAV to the pinned ASR endpoint and accepts text with metadata', async () => {
  const send = vi
    .fn<typeof fetch>()
    .mockResolvedValue(Response.json({ text: '更新 Aura，run tests。', duration_ms: 1000 }));
  vi.stubGlobal('fetch', send);
  const pcm = new Int16Array(16000);
  expect(
    await transcribeOnline(options, 'test-value', pcm, new AbortController().signal),
  ).toContain('run tests');
  const [url, init] = send.mock.calls[0]!;
  expect(url).toBe(official);
  expect(init?.redirect).toBe('error');
  expect(new Headers(init?.headers).get('authorization')).toBe('Bearer test-value');
  const form = init!.body as FormData;
  expect([...form.keys()]).toEqual(['file']);
  expect((form.get('file') as Blob).size).toBe(32044);
  await expect(
    transcribeOnline(
      options,
      'test-value',
      new Int16Array(MAX_SAMPLES + 1),
      new AbortController().signal,
    ),
  ).rejects.toThrow();
  expect(send).toHaveBeenCalledTimes(1);
});

test('a dedicated environment key stays in Main and never follows a switch to a custom service', async () => {
  vi.stubEnv('DEEPSEEK_API_KEY', 'from-environment');
  const { store, dir } = await create();
  await store.save({ ...options, service: 'openai', key: 'custom' });
  await store.save(options);
  expect(store.key(await store.read())).toBe('from-environment');
  expect(await readFile(join(dir, 'settings.json'), 'utf8')).not.toContain('from-environment');
  await store.save({ ...options, key: 'official-only' });
  expect(store.key(await store.read())).toBe('official-only');
  await store.save({ ...options, service: 'openai' });
  expect(store.key(await store.read())).toBe('custom');
  await store.save({ ...options, clearKey: true });
  expect(store.key(await store.read())).toBe('from-environment');
});
test('an absent DeepSeek key cannot use the old compatibility credential', async () => {
  vi.stubEnv('DEEPSEEK_API_KEY', '');
  const { store } = await create();
  await store.save({ ...options, service: 'openai', key: 'other-only' });
  await expect(store.save(options)).rejects.toThrow(/DeepSeek/u);
  expect(store.key(await store.read())).toBe('other-only');
});
test('a credential rejection is actionable and does not echo the response', async () => {
  const send = vi
    .fn<typeof fetch>()
    .mockResolvedValue(new Response('private failure', { status: 401 }));
  vi.stubGlobal('fetch', send);
  await expect(
    transcribeOnline(options, 'test-value', new Int16Array(16000), new AbortController().signal),
  ).rejects.toThrow(/DeepSeek.*密钥/u);
  expect(send).toHaveBeenCalledTimes(1);
});
