import { randomUUID } from 'node:crypto';
import { join } from 'node:path';
import {
  app,
  ipcMain,
  net,
  safeStorage,
  type IpcMainInvokeEvent,
  type Session,
  type WebContents,
} from 'electron';
import {
  MAX_SAMPLES,
  MAX_SECONDS,
  SAMPLE_RATE,
  SPEECH_CHANNEL,
  type SpeechSave,
  type SpeechStatus,
} from '../../shared/speech.js';
import { SpeechSettings, SpeechIssue, speechEndpoint } from './settings.js';
import { LocalModel } from './model.js';
import { OfflineRecognizer } from './offline.js';
import { transcribeOnline } from './online.js';

interface Capture {
  id: string;
  contents: WebContents;
  at: number;
  prefs: Awaited<ReturnType<SpeechSettings['read']>>;
  cancel: AbortController;
  permitted: boolean;
  inFlight: boolean;
  samples: number;
  previewSamples: number;
}
export function registerSpeech(
  session: Session,
  root: string,
  current: () => WebContents | undefined,
  trust: (e: IpcMainInvokeEvent) => void,
  allowed: (url: string) => boolean,
) {
  const dir = join(root, 'speech');
  const settings = new SpeechSettings(dir, safeStorage);
  const model = new LocalModel(join(dir, 'sensevoice-2024-07-17'), (input, init) =>
    net.fetch(input, init),
  );
  const local = new OfflineRecognizer(model.dir);
  let capture: Capture | undefined;
  const release = () => {
    if (capture?.prefs.provider === 'local' && capture.prefs.idle === 'release') local.dispose();
    capture?.cancel.abort();
    capture = undefined;
  };
  app.once('before-quit', () => {
    release();
    model.cancel();
    local.dispose();
  });
  const status = async (): Promise<SpeechStatus> => {
    const { secret, deepSeekSecret, ...prefs } = await settings.read();
    return {
      ...prefs,
      hasKey: !!secret,
      hasDeepSeekKey: !!deepSeekSecret,
      deepSeekEnvironment: !!process.env['DEEPSEEK_API_KEY']?.trim(),
      installed: await model.ready(),
      downloading: model.downloading,
    };
  };
  const eligible = (contents: WebContents | null, main: boolean, url: string | undefined) =>
    capture !== undefined &&
    contents === current() &&
    contents === capture.contents &&
    main &&
    !!url &&
    allowed(url) &&
    !capture.inFlight &&
    !capture.samples &&
    !capture.previewSamples &&
    Date.now() - capture.at < 15000;
  session.setPermissionCheckHandler(
    (contents, permission, _origin, details) =>
      permission === 'media' &&
      details.mediaType === 'audio' &&
      eligible(contents, details.isMainFrame, details.requestingUrl),
  );
  session.setPermissionRequestHandler((contents, permission, accept, details) => {
    const allow =
      permission === 'media' &&
      'mediaTypes' in details &&
      details.mediaTypes?.length === 1 &&
      details.mediaTypes[0] === 'audio' &&
      !!capture &&
      !capture.permitted &&
      eligible(contents, details.isMainFrame, details.requestingUrl);
    if (allow && capture) capture.permitted = true;
    accept(allow);
  });
  const invoke = async (
    contents: WebContents,
    action: unknown,
    input: unknown,
    pcm: unknown,
    final: unknown,
  ) => {
    switch (action) {
      case 'status':
        return status();
      case 'install':
        try {
          await model.install();
        } catch {
          throw new SpeechIssue('模型下载未完成或校验不通过，请检查网络和磁盘后重试。');
        }
        return status();
      case 'cancelInstall':
        model.cancel();
        return status();
      case 'save':
        if (capture) throw new SpeechIssue('请先结束当前录音。');
        await settings.save(input as SpeechSave);
        local.dispose();
        return status();
      case 'prepare': {
        const prefs = await settings.read();
        if (prefs.provider === 'online') settings.key(prefs);
        if (prefs.provider === 'local' && !(await model.ready()))
          throw new SpeechIssue('请到设置 → 通用 → 语音输入下载本地模型。');
        if (capture || current() !== contents) throw new SpeechIssue('请先结束当前录音。');
        const id = randomUUID();
        capture = {
          id,
          contents,
          at: Date.now(),
          prefs,
          cancel: new AbortController(),
          permitted: false,
          inFlight: false,
          samples: 0,
          previewSamples: 0,
        };
        const close = () => {
          if (capture?.id === id) release();
        };
        const timer = setTimeout(close, (MAX_SECONDS + 145) * 1000);
        contents.once('destroyed', close);
        contents.once('render-process-gone', close);
        contents.once('did-navigate', close);
        capture.cancel.signal.addEventListener(
          'abort',
          () => {
            clearTimeout(timer);
            contents.off('destroyed', close);
            contents.off('render-process-gone', close);
            contents.off('did-navigate', close);
          },
          { once: true },
        );
        return {
          id,
          provider: prefs.provider,
          clean: prefs.clean,
          destination: prefs.provider === 'online' ? new URL(speechEndpoint(prefs)).host : '',
        };
      }
      case 'cancel':
        if (capture?.id === input) release();
        return true;
      case 'transcribe': {
        const job = capture;
        const preview = final === 'preview';
        if (
          !job ||
          !job.at ||
          !job.permitted ||
          input !== job.id ||
          job.inFlight ||
          (typeof final !== 'boolean' && !(preview && job.prefs.provider === 'local')) ||
          contents !== job.contents
        )
          throw new SpeechIssue('本次录音已过期，请重新录制。');
        job.inFlight = true;
        try {
          if (
            !(pcm instanceof Int16Array) ||
            !pcm.length ||
            (pcm.length < 2400 && !job.samples && !job.previewSamples) ||
            (preview ? job.previewSamples : job.samples) + pcm.length > MAX_SAMPLES ||
            (preview && pcm.length > 3.2 * SAMPLE_RATE) ||
            (final !== true && pcm.length < 8000)
          )
            throw new SpeechIssue('请录制 0.15 到 120 秒的语音。');
          if (preview) job.previewSamples += pcm.length;
          else job.samples += pcm.length;
          // A valid phrase can end in less than the recognizer minimum at
          // the recording limit. Count only captured samples and pad once.
          const audio = pcm.length < 2400 ? new Int16Array(2400) : pcm;
          if (audio !== pcm) audio.set(pcm);
          const { prefs, cancel } = job;
          const result =
            prefs.provider === 'local'
              ? await local.run(
                  audio,
                  prefs.idle === 'release' ? 'balanced' : prefs.idle,
                  cancel.signal,
                )
              : await transcribeOnline(prefs, settings.key(prefs), audio, cancel.signal);
          cancel.signal.throwIfAborted();
          if (result.length > 64000) throw new SpeechIssue('转写结果过长，请缩短录音。');
          return result.trim();
        } catch (error) {
          if (job === capture) release();
          throw error;
        } finally {
          job.inFlight = false;
          if (final === true && job === capture) release();
        }
      }
      default:
        throw new SpeechIssue('不支持的语音操作。');
    }
  };
  ipcMain.handle(
    SPEECH_CHANNEL,
    async (event, action: unknown, input: unknown, pcm: unknown, final: unknown = true) => {
      trust(event);
      try {
        return { ok: true, value: await invoke(event.sender, action, input, pcm, final) };
      } catch (error) {
        return {
          ok: false,
          message:
            error instanceof SpeechIssue ? error.message : '语音操作失败，请检查设置或稍后再试。',
        };
      }
    },
  );
}
