import { ipcRenderer } from 'electron';
import {
  SPEECH_CHANNEL,
  MAX_SAMPLES,
  isPreferences,
  type CaptureGrant,
  type SpeechApi,
  type SpeechStatus,
  type Reply,
} from '../shared/speech.js';

const status = (v: unknown): v is SpeechStatus =>
  isPreferences(v) &&
  'hasKey' in v &&
  typeof v.hasKey === 'boolean' &&
  'hasDeepSeekKey' in v &&
  typeof v.hasDeepSeekKey === 'boolean' &&
  'deepSeekEnvironment' in v &&
  typeof v.deepSeekEnvironment === 'boolean' &&
  'installed' in v &&
  typeof v.installed === 'boolean' &&
  'downloading' in v &&
  (v.downloading === null || typeof v.downloading === 'number');
const grant = (v: unknown): v is CaptureGrant =>
  !!v &&
  typeof v === 'object' &&
  'id' in v &&
  typeof v.id === 'string' &&
  'provider' in v &&
  (v.provider === 'local' || v.provider === 'online') &&
  'destination' in v &&
  typeof v.destination === 'string' &&
  'clean' in v &&
  typeof v.clean === 'boolean';
async function request<T>(
  action: keyof SpeechApi,
  guard: (value: unknown) => value is T,
  ...args: unknown[]
): Promise<Reply<T>> {
  const reply: unknown = await ipcRenderer
    .invoke(SPEECH_CHANNEL, action, ...args)
    .catch(() => undefined);
  if (reply && typeof reply === 'object' && 'ok' in reply) {
    if (reply.ok === true && 'value' in reply && guard(reply.value))
      return { ok: true, value: reply.value };
    if (reply.ok === false && 'message' in reply && typeof reply.message === 'string')
      return { ok: false, message: reply.message };
  }
  return { ok: false, message: '语音服务没有响应，请重试。' };
}
export const speech: SpeechApi = {
  status: () => request('status', status),
  save: (settings) => request('save', status, settings),
  install: () => request('install', status),
  cancelInstall: () => request('cancelInstall', status),
  prepare: () =>
    navigator.userActivation.isActive
      ? request('prepare', grant)
      : Promise.resolve({ ok: false, message: '请点击麦克风开始录音。' }),
  cancel: (id) => request('cancel', (v): v is true => v === true, id),
  transcribe: (id, pcm, final = true) =>
    pcm instanceof Int16Array && pcm.length <= MAX_SAMPLES
      ? request('transcribe', (v): v is string => typeof v === 'string', id, pcm, final)
      : Promise.resolve({ ok: false, message: '录音格式或长度不合适。' }),
};
