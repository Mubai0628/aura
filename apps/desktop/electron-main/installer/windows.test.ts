// @vitest-environment node
import { BrowserWindow, ipcMain } from 'electron';
import { expect, test, vi } from 'vitest';
import { EXIT_ANSWER, EXIT_QUESTION, type ExitQuestion } from '../../shared/installer-exit.js';
import { installedWindows } from './windows.js';

vi.mock('electron', async () => {
  const { EventEmitter } = await import('node:events');
  return {
    ipcMain: new EventEmitter(),
    BrowserWindow: { getAllWindows: vi.fn() },
    dialog: { showMessageBox: vi.fn() },
  };
});

test('only the polled Aura top frame may answer, and navigation invalidates its receipt', async () => {
  const frame = { url: 'aura://app/', processId: 31, routingId: 12 };
  const contents = {
    id: 7,
    mainFrame: frame,
    getURL: () => frame.url,
    isDestroyed: () => false,
    send: vi.fn(),
  };
  const window = {
    id: 1,
    webContents: contents,
    isDestroyed: () => false,
  } as unknown as BrowserWindow;
  vi.mocked(BrowserWindow.getAllWindows).mockReturnValue([window]);
  const participants = new Map([[7, 'renderer']]);
  const participant = installedWindows(participants)[0]!;
  const question: ExitQuestion = { id: 'a'.repeat(32), phase: 'intent' };
  const signal = new AbortController();
  const answer = participant.ask(question, signal.signal);
  expect(contents.send).toHaveBeenCalledWith(EXIT_QUESTION, question);
  const yes = { result: 'ok', drafts: 1 };
  const event = { sender: contents, senderFrame: frame };
  ipcMain.emit(EXIT_ANSWER, { ...event, sender: {} }, question, yes);
  ipcMain.emit(EXIT_ANSWER, { ...event, senderFrame: { ...frame } }, question, yes);
  ipcMain.emit(EXIT_ANSWER, event, { ...question, id: 'b'.repeat(32) }, yes);
  ipcMain.emit(EXIT_ANSWER, event, question, { ...yes, secret: 'unexpected' });
  expect(ipcMain.listenerCount(EXIT_ANSWER)).toBe(1);
  contents.mainFrame = { ...frame, routingId: 77 };
  expect(installedWindows(participants)[0]!.key).not.toBe(participant.key);
  ipcMain.emit(EXIT_ANSWER, event, question, yes);
  signal.abort();
  expect((await answer).result).toBe('failed');
  expect(ipcMain.listenerCount(EXIT_ANSWER)).toBe(0);
  const current = installedWindows(participants)[0]!;
  const next = current.ask(question, new AbortController().signal);
  ipcMain.emit(EXIT_ANSWER, { sender: contents, senderFrame: contents.mainFrame }, question, yes);
  expect(await next).toEqual(yes);
  expect(ipcMain.listenerCount(EXIT_ANSWER)).toBe(0);
});
