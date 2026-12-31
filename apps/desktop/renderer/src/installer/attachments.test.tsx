import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { resetComposerDraftsForTests } from '../agent-session/composer-drafts';
import { resetKeptDraftsForTests, useKeptDraft } from '../agent-session/kept-draft';
import { answerInstaller } from './answer';
import { resumeWindow } from './participants';

afterEach(() => {
  resumeWindow();
  cleanup();
  resetKeptDraftsForTests();
  resetComposerDraftsForTests();
  localStorage.clear();
  vi.unstubAllGlobals();
});

test('attachment transactions must finish and failed writes keep the original draft for retry', async () => {
  const id = 'e'.repeat(32);
  const put = vi.fn();
  const created = Promise.withResolvers<IDBTransaction>();
  const transaction = vi.fn(() => {
    const tx = { objectStore: () => ({ put }) } as unknown as IDBTransaction;
    if (!createdOnce) {
      createdOnce = true;
      created.resolve(tx);
    } else {
      queueMicrotask(() => tx.oncomplete?.(new Event('complete')));
    }
    return tx;
  });
  let createdOnce = false;
  vi.stubGlobal('indexedDB', {
    open: () => {
      const request = { result: { transaction } } as unknown as IDBOpenDBRequest;
      queueMicrotask(() => request.onsuccess?.(new Event('success')));
      return request;
    },
  });
  const { result, unmount } = renderHook(() =>
    useKeptDraft('attachments', 'session', [] as string[]),
  );
  act(() => result.current.update(['test-attachment']));
  unmount();
  const reported = vi.fn();
  const saving = answerInstaller({ id, phase: 'seal' }).then(reported);
  const write = await created.promise;
  expect(transaction).toHaveBeenCalledWith('extra', 'readwrite', { durability: 'strict' });
  expect(reported).not.toHaveBeenCalled();
  write.onabort?.(new Event('abort'));
  await saving;
  expect(reported).toHaveBeenCalledWith({ result: 'drafts', drafts: 1 });
  await answerInstaller({ id, phase: 'resume' });
  const retry = await answerInstaller({ id: 'f'.repeat(32), phase: 'seal' });
  expect(retry).toEqual({ result: 'ok', drafts: 1 });
  expect(put).toHaveBeenLastCalledWith(['test-attachment'], 'attachments:session');
});
