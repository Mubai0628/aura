// @vitest-environment node
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, vi, test, afterEach } from 'vitest';
import { defaults, SAMPLE_RATE } from '../../shared/speech.js';
import { SpeechSettings } from './settings.js';
import { LocalModel } from './model.js';
import { transcribeOnline } from './online.js';
import { segments } from './segments.js';

let folder: string | undefined;
async function temp() {
  folder = await mkdtemp(join(tmpdir(), 'aura-speech-'));
  return folder;
}
afterEach(async () => {
  if (folder) await rm(folder, { recursive: true });
  folder = undefined;
  vi.unstubAllGlobals();
});

test('saves only protected keys and refuses to reuse one at a different host', async () => {
  const dir = await temp();
  const store = new SpeechSettings(dir, {
    isEncryptionAvailable: () => true,
    encryptString: (s) => Buffer.from(s.split('').reverse().join('')),
    decryptString: (b) => b.toString().split('').reverse().join(''),
  });
  expect((await store.read()).provider).toBe('local');
  const prefs = {
    ...defaults,
    provider: 'online' as const,
    endpoint: 'https://example.org/v1/audio/transcriptions',
  };
  await store.save({ ...prefs, key: 'sample input' });
  expect(await readFile(join(dir, 'settings.json'), 'utf8')).not.toContain('sample input');
  expect(store.key(await store.read())).toBe('sample input');
  await expect(store.save({ ...prefs, endpoint: 'https://other.example/record' })).rejects.toThrow(
    /密钥/u,
  );
  await expect(store.save({ ...prefs, endpoint: 'http://example.org/audio' })).rejects.toThrow(
    /HTTPS/u,
  );
  await store.save({ ...prefs, clearKey: true });
  expect(store.key(await store.read())).toBe('');
});
test('invalid local model content is never installed', async () => {
  const dir = await temp();
  const model = new LocalModel(dir, async () => new Response(new Uint8Array(315894)));
  await expect(model.install()).rejects.toThrow();
  expect(await model.ready()).toBe(false);
  expect(await readdir(dir)).toEqual([]);
});
test('offline silence and long speech stay bounded', () => {
  const pcm = new Int16Array(47 * SAMPLE_RATE);
  expect(segments(pcm)).toEqual([]);
  pcm.fill(1700);
  expect(segments(pcm).every((part) => part.length <= 22 * SAMPLE_RATE)).toBe(true);
  expect(segments(pcm).reduce((sum, p) => sum + p.length, 0)).toBe(pcm.length);
  pcm.fill(0, 4 * SAMPLE_RATE, 6 * SAMPLE_RATE);
  expect(segments(pcm)[0]!.length).toBeLessThan(5 * SAMPLE_RATE);
});
test('explicit online transcription uses PCM WAV and does not follow redirects or send a draft', async () => {
  const send = vi
    .fn<(url: string, options: RequestInit) => Promise<Response>>()
    .mockResolvedValue(Response.json({ text: '你好 Aura' }));
  vi.stubGlobal('fetch', send);
  const prefs = {
    ...defaults,
    provider: 'online' as const,
    endpoint: 'https://voice.example/audio/transcriptions',
  };
  const pcm = new Int16Array([10, -20, 300]);
  expect(await transcribeOnline(prefs, '', pcm, new AbortController().signal)).toBe('你好 Aura');
  const request = send.mock.calls[0]![1];
  expect(send.mock.calls[0]![0]).toBe(prefs.endpoint);
  expect(request.redirect).toBe('error');
  const form = request.body as FormData;
  expect([...form.keys()]).toEqual(['model', 'file']);
  const bytes = Buffer.from(await (form.get('file') as Blob).arrayBuffer());
  expect(bytes.toString('ascii', 0, 4)).toBe('RIFF');
  expect(bytes.readUInt32LE(24)).toBe(SAMPLE_RATE);
  expect(bytes.readInt16LE(46)).toBe(-20);
});
