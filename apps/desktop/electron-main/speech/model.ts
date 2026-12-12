import { createHash, randomUUID } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { mkdir, open, rename, stat, unlink } from 'node:fs/promises';
import { join } from 'node:path';

const BASE =
  'https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/';
const files = [
  {
    name: 'tokens.txt',
    bytes: 315894,
    hash: 'f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc',
  },
  {
    name: 'model.int8.onnx',
    bytes: 239233841,
    hash: 'c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51',
  },
];
const total = files.reduce((sum, file) => sum + file.bytes, 0);
export class LocalModel {
  private progress: number | null = null;
  private operation: AbortController | undefined;
  private readonly verified = new Map<string, string>();
  constructor(
    readonly dir: string,
    private readonly fetchFile: (url: string, options: RequestInit) => Promise<Response>,
  ) {}
  get downloading() {
    return this.progress;
  }
  cancel() {
    this.operation?.abort();
  }
  private async valid(file: (typeof files)[number]) {
    const path = join(this.dir, file.name);
    try {
      const info = await stat(path);
      if (!info.isFile() || info.size !== file.bytes) return false;
      const stamp = [info.ino, info.ctimeMs, info.mtimeMs].join('/');
      if (this.verified.get(path) === stamp) return true;
      const hash = createHash('sha256');
      for await (const chunk of createReadStream(path)) hash.update(chunk);
      if (hash.digest('hex') !== file.hash) return false;
      this.verified.set(path, stamp);
      return true;
    } catch {
      return false;
    }
  }
  async ready() {
    for (const file of files) if (!(await this.valid(file))) return false;
    return true;
  }
  async install() {
    if (this.operation) throw new Error();
    const operation = new AbortController();
    this.operation = operation;
    this.progress = 0;
    const signal = AbortSignal.any([operation.signal, AbortSignal.timeout(20 * 60_000)]);
    try {
      await mkdir(this.dir, { recursive: true });
      let done = 0;
      for (const file of files) {
        if (!(await this.valid(file))) {
          const response = await this.fetchFile(BASE + file.name, {
            signal,
            credentials: 'omit',
            referrerPolicy: 'no-referrer',
          });
          if (!response.ok || !response.body) throw new Error();
          const temp = join(this.dir, randomUUID() + '.part');
          const handle = await open(temp, 'wx', 0o600);
          try {
            const reader = response.body.getReader();
            const hash = createHash('sha256');
            let bytes = 0;
            try {
              while (true) {
                signal.throwIfAborted();
                const chunk = await reader.read();
                if (chunk.done) break;
                bytes += chunk.value.byteLength;
                if (bytes > file.bytes) throw new Error();
                hash.update(chunk.value);
                await handle.writeFile(chunk.value);
                this.progress = (done + bytes) / total;
              }
            } finally {
              await reader.cancel().catch(() => undefined);
              await handle.close();
            }
            signal.throwIfAborted();
            if (bytes !== file.bytes || hash.digest('hex') !== file.hash) throw new Error();
            await rename(temp, join(this.dir, file.name));
          } finally {
            await unlink(temp).catch(() => undefined);
          }
        }
        done += file.bytes;
      }
    } finally {
      operation.abort();
      this.progress = null;
      this.operation = undefined;
    }
  }
}
