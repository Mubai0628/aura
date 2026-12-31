import { BrowserWindow, dialog, ipcMain, type IpcMainEvent } from 'electron';
import {
  EXIT_ANSWER,
  EXIT_QUESTION,
  isExitAnswer,
  isExitQuestion,
  type ExitAnswer,
  type ExitQuestion,
} from '../../shared/installer-exit.js';
import type { Participant } from './coordination.js';

/** The content and top frame that were present at inspection must answer the same private poll. */
function ask(
  window: BrowserWindow,
  question: ExitQuestion,
  signal: AbortSignal,
): Promise<ExitAnswer> {
  const contents = window.webContents;
  const frame = contents.mainFrame;
  return new Promise((resolve) => {
    const end = (value: ExitAnswer) => {
      clearTimeout(timer);
      ipcMain.removeListener(EXIT_ANSWER, reply);
      signal.removeEventListener('abort', fail);
      resolve(value);
    };
    const fail = () => end({ result: 'failed', drafts: 0 });
    const reply = (event: IpcMainEvent, prompt: unknown, answer: unknown) => {
      if (
        event.sender !== contents ||
        event.senderFrame !== frame ||
        contents.isDestroyed() ||
        frame !== contents.mainFrame ||
        !frame.url.startsWith('aura://app/') ||
        !isExitQuestion(prompt) ||
        prompt.id !== question.id ||
        prompt.phase !== question.phase ||
        !isExitAnswer(answer)
      )
        return;
      end(answer);
    };
    const timer = setTimeout(fail, question.phase === 'save' ? 90_000 : 10_000);
    if (signal.aborted) return fail();
    signal.addEventListener('abort', fail, { once: true });
    ipcMain.on(EXIT_ANSWER, reply);
    try {
      contents.send(EXIT_QUESTION, question);
    } catch {
      fail();
    }
  });
}

export function installedWindows(instances: Map<number, string>): Participant[] {
  return BrowserWindow.getAllWindows()
    .filter((item) => !item.isDestroyed())
    .sort((a, b) => a.id - b.id)
    .map((window): Participant => {
      const contents = window.webContents;
      const instance = instances.get(contents.id);
      const auxiliary = instance === undefined;
      return {
        key: [
          window.id,
          contents.id,
          instance ?? 'auxiliary',
          contents.mainFrame.processId,
          contents.mainFrame.routingId,
        ].join('/'),
        async approve({ version, action }, signal) {
          if (signal.aborted || window.isDestroyed()) return false;
          if (window.isMinimized()) window.restore();
          window.show();
          const result = await dialog.showMessageBox(window, {
            title: 'Aura 安装程序',
            message:
              action === 'repair' ? `退出并修复 Aura ${version}？` : `退出并安装 Aura ${version}？`,
            detail:
              '所有窗口都同意后才会保存并退出。未发送的草稿不会自动发出，正在运行的工作会阻止安装。',
            buttons: ['稍后', '同意退出'],
            defaultId: 0,
            cancelId: 0,
            type: 'question',
            signal,
          });
          return !signal.aborted && result.response === 1;
        },
        async ask(question, signal) {
          // An auxiliary native window (for example DevTools) gets its own vote, no Aura IPC.
          if (auxiliary)
            return {
              result: contents.getURL().startsWith('aura://app/') ? 'failed' : 'ok',
              drafts: 0,
            };
          if (contents.isDestroyed() || !contents.getURL().startsWith('aura://app/'))
            return { result: 'failed', drafts: 0 };
          return ask(window, question, signal);
        },
        resume(id) {
          if (!auxiliary && !contents.isDestroyed())
            contents.send(EXIT_QUESTION, { id, phase: 'resume' } satisfies ExitQuestion);
        },
      };
    });
}
