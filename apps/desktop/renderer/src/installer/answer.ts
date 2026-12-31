import type { ExitAnswer, ExitQuestion } from '../../../shared/installer-exit';
import { draftCount, flushComposerDrafts } from '../agent-session/composer-drafts';
import { flushKeptDrafts } from '../agent-session/kept-draft';
import { hasUnconfirmedSending } from '../agent-session/sending';
import { flushOpenSession } from '../open-session';
import { flushWorkspaceLayout } from '../ui-preferences';
import { exitBlocker, pauseWindow, resumeWindow, saveEditors } from './participants';

export async function answerInstaller({ id, phase }: ExitQuestion): Promise<ExitAnswer> {
  const result = (value: ExitAnswer['result']): ExitAnswer => ({
    result: value,
    drafts: draftCount(),
  });
  if (phase === 'inspect') return result('ok');
  if (phase === 'resume') {
    resumeWindow(id);
    return result('ok');
  }
  const signal = pauseWindow(id);
  if (!signal) return result('busy');
  const reason = exitBlocker();
  if (reason) return result(reason);
  if (hasUnconfirmedSending()) return result('busy');
  if (phase === 'intent') return result('ok');
  if (phase === 'save') {
    const saved = await saveEditors(signal);
    if (saved !== 'ok') return result(saved);
    if (signal.aborted) return result('cancelled');
    document.body.inert = true;
    return result(exitBlocker() ?? 'ok');
  }

  // Only after all the editable participants have approved. No form values or secrets are
  // serialized. Continue to use the real draft, attachment and window preference stores.
  document.body.inert = true;
  try {
    await flushKeptDrafts();
    if (signal.aborted) return result('cancelled');
    if (hasUnconfirmedSending()) return result('busy');
    flushComposerDrafts();
    flushWorkspaceLayout();
    flushOpenSession();
    return result(exitBlocker() ?? 'ok');
  } catch {
    return result('drafts');
  }
}

export function listenForInstaller(): () => void {
  const off = window.aura?.v1?.onInstallerExit?.(answerInstaller);
  return () => {
    off?.();
    resumeWindow();
  };
}
