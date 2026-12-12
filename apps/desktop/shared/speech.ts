export const SPEECH_CHANNEL = 'aura:v1:speech';
export const SAMPLE_RATE = 16000;
export const MAX_SECONDS = 120;
export const MAX_SAMPLES = MAX_SECONDS * SAMPLE_RATE;
export const DEEPSEEK_ASR = 'https://api.deepseek.com/v1/tools/asr';

export interface SpeechPreferences {
  provider: 'local' | 'online';
  /** Absent in older configurations, which used the compatibility endpoint. */
  service?: 'openai' | 'deepseek';
  /** Trade time to first word against idle memory without changing the model. */
  idle: 'release' | 'balanced' | 'warm';
  clean: boolean;
  endpoint: string;
  model: string;
}
export const defaults: SpeechPreferences = {
  provider: 'local',
  service: 'openai',
  idle: 'balanced',
  clean: true,
  endpoint: '',
  model: 'whisper-1',
};
export interface SpeechStatus extends SpeechPreferences {
  hasKey: boolean;
  hasDeepSeekKey: boolean;
  deepSeekEnvironment: boolean;
  installed: boolean;
  /** Ratio of verified and in-flight model bytes, null when idle. */
  downloading: number | null;
}
export type Reply<T> = { ok: true; value: T } | { ok: false; message: string };
export type SpeechSave = SpeechPreferences & { key?: string; clearKey?: boolean };
export interface CaptureGrant {
  id: string;
  provider: SpeechPreferences['provider'];
  destination: string;
  clean: boolean;
}
export interface SpeechApi {
  status(): Promise<Reply<SpeechStatus>>;
  save(settings: SpeechSave): Promise<Reply<SpeechStatus>>;
  install(): Promise<Reply<SpeechStatus>>;
  cancelInstall(): Promise<Reply<SpeechStatus>>;
  prepare(): Promise<Reply<CaptureGrant>>;
  cancel(id: string): Promise<Reply<true>>;
  transcribe(id: string, pcm: Int16Array, final?: boolean | 'preview'): Promise<Reply<string>>;
}

export const isPreferences = (value: unknown): value is SpeechPreferences => {
  if (!value || typeof value !== 'object') return false;
  const v = value as Partial<SpeechPreferences>;
  return (
    (v.provider === 'local' || v.provider === 'online') &&
    (v.service === undefined || v.service === 'openai' || v.service === 'deepseek') &&
    (v.idle === 'release' || v.idle === 'balanced' || v.idle === 'warm') &&
    typeof v.clean === 'boolean' &&
    typeof v.endpoint === 'string' &&
    v.endpoint.length <= 1024 &&
    typeof v.model === 'string' &&
    v.model.length <= 128
  );
};
