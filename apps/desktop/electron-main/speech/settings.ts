import { randomUUID } from 'node:crypto';
import { mkdir, readFile, rename, unlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import {
  defaults,
  DEEPSEEK_ASR,
  isPreferences,
  type SpeechPreferences,
  type SpeechSave,
} from '../../shared/speech.js';

interface SecretStore {
  isEncryptionAvailable(): boolean;
  encryptString(plain: string): Buffer;
  decryptString(encrypted: Buffer): string;
}
type RecordOnDisk = SpeechPreferences & { secret?: string; deepSeekSecret?: string };
export class SpeechIssue extends Error {}
export function speechEndpoint(prefs: SpeechPreferences) {
  return prefs.service === 'deepseek' ? DEEPSEEK_ASR : prefs.endpoint;
}
function checked({
  provider,
  service = 'openai',
  model,
  endpoint,
  clean,
  idle,
}: SpeechPreferences): SpeechPreferences {
  endpoint = endpoint.trim();
  model = model.trim();
  const custom = provider === 'online' && service === 'openai';
  if (endpoint || custom) {
    try {
      const url = new URL(endpoint);
      if (
        url.protocol !== 'https:' ||
        url.username ||
        url.password ||
        url.search ||
        url.hash ||
        url.pathname === '/'
      )
        throw new Error();
    } catch {
      throw new SpeechIssue('请输入完整的 HTTPS 转写地址，密钥请填在单独的输入框。');
    }
  }
  if (custom && !model) throw new SpeechIssue('请填写在线服务使用的语音模型名。');
  return { provider, service, model, endpoint, clean, idle };
}
export class SpeechSettings {
  private saving = false;
  private readonly file: string;
  constructor(
    private readonly dir: string,
    private readonly storage: SecretStore,
  ) {
    this.file = join(dir, 'settings.json');
  }
  async read(): Promise<RecordOnDisk> {
    try {
      const raw: unknown = JSON.parse(await readFile(this.file, 'utf8'));
      if (
        !isPreferences(raw) ||
        ('secret' in raw && typeof raw.secret !== 'string') ||
        ('deepSeekSecret' in raw && typeof raw.deepSeekSecret !== 'string')
      )
        throw new Error();
      const result: RecordOnDisk = checked(raw);
      if ('secret' in raw && typeof raw.secret === 'string') result.secret = raw.secret;
      if ('deepSeekSecret' in raw && typeof raw.deepSeekSecret === 'string')
        result.deepSeekSecret = raw.deepSeekSecret;
      return result;
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code === 'ENOENT') return { ...defaults };
      throw new SpeechIssue('语音配置无法读取，请检查文件权限或恢复有效的语音设置。');
    }
  }
  key(prefs: RecordOnDisk) {
    if (prefs.provider !== 'online') return '';
    const deep = prefs.service === 'deepseek';
    const encrypted = deep ? prefs.deepSeekSecret : prefs.secret;
    if (!encrypted) {
      if (!deep) return '';
      const value = process.env['DEEPSEEK_API_KEY']?.trim();
      if (!value)
        throw new SpeechIssue(
          '请在语音设置填写 DeepSeek API 密钥，或配置 DEEPSEEK_API_KEY 后重启 Aura。',
        );
      return value;
    }
    try {
      const binding: unknown = JSON.parse(
        this.storage.decryptString(Buffer.from(encrypted, 'base64')),
      );
      if (
        !binding ||
        typeof binding !== 'object' ||
        !('endpoint' in binding) ||
        binding.endpoint !== speechEndpoint(prefs) ||
        !('key' in binding) ||
        typeof binding.key !== 'string'
      )
        throw new Error();
      return binding.key;
    } catch {
      throw new SpeechIssue('无法解密此设备上的密钥，请重新填写语音密钥。');
    }
  }
  async save(input: SpeechSave) {
    if (this.saving) throw new SpeechIssue('正在保存语音设置，请稍后再试。');
    if (
      !isPreferences(input) ||
      (input.key !== undefined &&
        (typeof input.key !== 'string' || input.key.length > 4096 || /[\r\n]/u.test(input.key))) ||
      (input.clearKey !== undefined && typeof input.clearKey !== 'boolean')
    )
      throw new SpeechIssue('请检查语音配置。');
    this.saving = true;
    try {
      const prev = await this.read();
      const next: RecordOnDisk = checked(input);
      const slot = next.service === 'deepseek' ? 'deepSeekSecret' : 'secret';
      // Switching service must never rebind the key of another service.
      if (prev.secret) next.secret = prev.secret;
      if (prev.deepSeekSecret) next.deepSeekSecret = prev.deepSeekSecret;
      if (slot === 'deepSeekSecret') {
        next.endpoint = prev.endpoint;
        next.model = prev.model;
      }
      if (input.key?.trim()) {
        const endpoint = speechEndpoint(next);
        if (!endpoint) throw new SpeechIssue('请先设置转写地址。');
        if (!this.storage.isEncryptionAvailable())
          throw new SpeechIssue('系统加密服务不可用，密钥未保存。');
        next[slot] = this.storage
          .encryptString(JSON.stringify({ endpoint, key: input.key.trim() }))
          .toString('base64');
      } else if (input.clearKey) {
        delete next[slot];
      } else if (slot === 'secret' && prev.secret && next.endpoint !== prev.endpoint) {
        throw new SpeechIssue('转写地址已更改，请重新填写密钥或勾选清除旧密钥。');
      }
      if (next.provider === 'online' && slot === 'deepSeekSecret') this.key(next);
      await mkdir(this.dir, { recursive: true });
      const temp = this.file + '.' + randomUUID();
      try {
        await writeFile(temp, JSON.stringify(next), { flag: 'wx', mode: 0o600 });
        await rename(temp, this.file);
      } finally {
        await unlink(temp).catch(() => undefined);
      }
    } finally {
      this.saving = false;
    }
  }
}
