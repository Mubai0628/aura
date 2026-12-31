import { ipcRenderer, type IpcRendererEvent } from 'electron';
import {
  EXIT_ANSWER,
  EXIT_QUESTION,
  isExitAnswer,
  isExitQuestion,
  type InstallerListener,
} from '../shared/installer-exit.js';

export function onInstallerExit(listener: InstallerListener): () => void {
  const answer = (_event: IpcRendererEvent, question: unknown) => {
    if (!isExitQuestion(question)) return;
    const failed = () => ipcRenderer.send(EXIT_ANSWER, question, { result: 'failed', drafts: 0 });
    void Promise.resolve()
      .then(() => listener({ ...question }))
      .then((result) => {
        if (question.phase === 'resume') return;
        if (!isExitAnswer(result)) return failed();
        ipcRenderer.send(EXIT_ANSWER, question, { drafts: result.drafts, result: result.result });
      }, failed);
  };
  ipcRenderer.on(EXIT_QUESTION, answer);
  return () => ipcRenderer.removeListener(EXIT_QUESTION, answer);
}
