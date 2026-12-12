import { MAX_SAMPLES, SAMPLE_RATE, type SpeechPreferences } from '../../shared/speech.js';
import { speechEndpoint, SpeechIssue } from './settings.js';

export function wave(pcm: Int16Array) {
  const bytes = new Uint8Array(44 + pcm.byteLength);
  const h = Buffer.from(bytes.buffer);
  h.write('RIFF', 0);
  h.writeUInt32LE(36 + pcm.byteLength, 4);
  h.write('WAVEfmt ', 8);
  h.writeUInt32LE(16, 16);
  h.writeUInt16LE(1, 20);
  h.writeUInt16LE(1, 22);
  h.writeUInt32LE(SAMPLE_RATE, 24);
  h.writeUInt32LE(SAMPLE_RATE * 2, 28);
  h.writeUInt16LE(2, 32);
  h.writeUInt16LE(16, 34);
  h.write('data', 36);
  h.writeUInt32LE(pcm.byteLength, 40);
  bytes.set(new Uint8Array(pcm.buffer, pcm.byteOffset, pcm.byteLength), 44);
  return new Blob([bytes], { type: 'audio/wav' });
}
export async function transcribeOnline(
  prefs: SpeechPreferences,
  key: string,
  pcm: Int16Array,
  cancel: AbortSignal,
) {
  if (prefs.provider !== 'online' || !pcm.length || pcm.length > MAX_SAMPLES)
    throw new SpeechIssue('请确认在线转写已启用，且录音未超过 120 秒。');
  const deep = prefs.service === 'deepseek';
  if (deep && !key.trim()) throw new SpeechIssue('请先配置 DeepSeek API 密钥。');
  const body = new FormData();
  if (!deep) body.set('model', prefs.model);
  body.set('file', wave(pcm), 'voice.wav');
  const signal = AbortSignal.any([cancel, AbortSignal.timeout(90_000)]);
  const response = await fetch(speechEndpoint(prefs), {
    method: 'POST',
    redirect: 'error',
    signal,
    credentials: 'omit',
    headers: key ? { Authorization: 'Bearer ' + key } : {},
    body,
  }).catch(() => {
    throw new SpeechIssue(
      signal.aborted
        ? '转写已取消或超时，未自动重试。'
        : '无法连接转写服务，请检查网络。录音未自动重发。',
    );
  });
  if (!response.ok || !response.body) {
    await response.body?.cancel();
    if (deep) {
      const reason: Record<number, string> = {
        400: '未能读取这段录音，请重新录制。',
        401: '请检查 API 密钥是否有效。',
        402: '请检查账户余额。',
        403: '请检查密钥的语音识别权限。',
        413: '请将录音缩短到 120 秒内。',
        429: '请求较多，请稍后再试。',
        503: '服务繁忙，请稍后再试。',
        504: '识别超时，请缩短录音后再试。',
      };
      throw new SpeechIssue(
        `DeepSeek 转写失败（HTTP ${response.status}）。${reason[response.status] ?? '请检查服务状态。'}`,
      );
    }
    throw new SpeechIssue(
      '在线转写失败（HTTP ' + response.status + '），请检查服务地址、模型和密钥。',
    );
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const part = await reader.read();
      if (part.done) break;
      size += part.value.byteLength;
      if (size > 512 * 1024) throw new Error();
      chunks.push(part.value);
    }
  } finally {
    await reader.cancel().catch(() => undefined);
  }
  const result: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'));
  if (
    !result ||
    typeof result !== 'object' ||
    !('text' in result) ||
    typeof result.text !== 'string'
  )
    throw new SpeechIssue('在线服务没有返回 text 字段，请检查转写接口。');
  return result.text;
}
