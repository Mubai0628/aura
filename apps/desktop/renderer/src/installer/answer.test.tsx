import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import {
  getComposerDraft,
  resetComposerDraftsForTests,
  updateComposerDraft,
} from '../agent-session/composer-drafts';
import { resetKeptDraftsForTests } from '../agent-session/kept-draft';
import { rememberOpenSession, readOpenSession } from '../open-session';
import { SettingsBoundary } from '../ui/unsaved-settings';
import { answerInstaller } from './answer';
import { resumeWindow, submissionsPaused, useExitBlocker } from './participants';

const id = 'c'.repeat(32);
beforeEach(() => {
  localStorage.clear();
  resetKeptDraftsForTests();
  resetComposerDraftsForTests();
});
afterEach(() => {
  resumeWindow();
  cleanup();
  vi.restoreAllMocks();
});

test('failed draft and open-session writes block release and retry without resending', async () => {
  const failing = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full');
  });
  rememberOpenSession({ workspaceId: 'workspace', sessionId: 'session' });
  updateComposerDraft('session', { text: 'not sent', needsReview: true });
  expect((await answerInstaller({ id, phase: 'intent' })).result).toBe('ok');
  expect(submissionsPaused()).toBe(true);
  expect((await answerInstaller({ id, phase: 'seal' })).result).toBe('drafts');
  await answerInstaller({ id, phase: 'resume' });
  expect(submissionsPaused()).toBe(false);
  failing.mockRestore();
  const result = await answerInstaller({ id, phase: 'seal' });
  expect(result).toEqual({ result: 'ok', drafts: 1 });
  resetComposerDraftsForTests();
  expect(getComposerDraft('session')).toMatchObject({ text: 'not sent', needsReview: true });
  expect(readOpenSession()?.sessionId).toBe('session');
});

test('recording needs the user to keep or discard its tail', async () => {
  function Recording() {
    useExitBlocker('recording');
    return null;
  }
  render(<Recording />);
  expect((await answerInstaller({ id, phase: 'intent' })).result).toBe('recording');
  await answerInstaller({ id, phase: 'resume' });
  expect(submissionsPaused()).toBe(false);
});

test.each(['继续编辑', '保存并离开', '舍弃'])(
  'pending settings use the existing %s action',
  async (action) => {
    const save = vi.fn(async () => false);
    const discard = vi.fn();
    render(
      <SettingsBoundary editor={{ dirty: true, name: '连接密钥', save, discard }}>
        <input type="password" defaultValue="synthetic-only" />
      </SettingsBoundary>,
    );
    let response: ReturnType<typeof answerInstaller>;
    act(() => {
      response = answerInstaller({ id, phase: 'save' });
    });
    fireEvent.click(await screen.findByRole('button', { name: action }));
    const result = await response!;
    expect(result.result).toBe(action === '舍弃' ? 'ok' : 'editor');
    expect(save).toHaveBeenCalledTimes(action === '保存并离开' ? 1 : 0);
    expect(discard).toHaveBeenCalledTimes(action === '舍弃' ? 1 : 0);
    expect(JSON.stringify(localStorage)).not.toContain('synthetic-only');
  },
);
