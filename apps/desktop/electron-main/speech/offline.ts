import { Worker } from 'node:worker_threads';
import type { SpeechPreferences } from '../../shared/speech.js';
import { SpeechIssue } from './settings.js';

const IDLE_MS = { release: 0, balanced: 60_000, warm: 300_000 };
export class OfflineRecognizer {
  private worker: Worker | undefined;
  private idle: NodeJS.Timeout | undefined;
  private active = false;
  constructor(private readonly dir: string) {}
  dispose() {
    clearTimeout(this.idle);
    const worker = this.worker;
    this.worker = undefined;
    void worker?.terminate();
  }
  async run(pcm: Int16Array, mode: SpeechPreferences['idle'], signal: AbortSignal) {
    signal.throwIfAborted();
    if (this.active) throw new SpeechIssue('已有语音正在识别。');
    clearTimeout(this.idle);
    if (!this.worker) {
      const worker = new Worker(new URL('./recognize.js', import.meta.url), {
        workerData: this.dir,
      });
      worker.on('exit', () => {
        if (this.worker === worker) this.worker = undefined;
      });
      this.worker = worker;
    }
    const worker = this.worker;
    this.active = true;
    try {
      return await new Promise<string>((resolve, reject) => {
        const cancel = AbortSignal.any([signal, AbortSignal.timeout(120_000)]);
        const cleanup = () => {
          worker.off('message', done);
          worker.off('error', fail);
          worker.off('exit', fail);
          cancel.removeEventListener('abort', fail);
        };
        const done = (text: string) => {
          cleanup();
          resolve(text);
        };
        const fail = () => {
          cleanup();
          this.dispose();
          reject(new SpeechIssue('未完成本地识别。请缩短录音或检查模型，录音未上传。'));
        };
        worker.once('message', done);
        worker.once('error', fail);
        worker.once('exit', fail);
        cancel.addEventListener('abort', fail, { once: true });
        worker.postMessage(pcm);
      });
    } finally {
      this.active = false;
      if (!IDLE_MS[mode]) this.dispose();
      else if (this.worker) this.idle = setTimeout(() => this.dispose(), IDLE_MS[mode]).unref();
    }
  }
}
