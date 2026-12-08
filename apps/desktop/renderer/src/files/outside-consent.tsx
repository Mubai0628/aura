import { useState, type ReactNode } from 'react';
import { QuestionDialog } from '../ui/QuestionDialog';

/**
 * Files outside the workspace the user said to open from a call's row: by conversation and file,
 * while the window is open. A restart asks again.
 */
const agreed = new Set<string>();
const key = (session: string, path: string) =>
  `${session}|${path.replaceAll('/', '\\').toLowerCase()}`;

/** Tests: every answer forgotten. */
export function forgetOutsideConsentsForTests(): void {
  agreed.clear();
}

/**
 * Asks before the first opening of a file outside the workspace in this conversation: `ask(run)`
 * runs `run` at once when the user already said yes, otherwise after a yes in `dialog`.
 */
export function useOutsideConsent(
  session: string,
  path: string,
): { ask: (run: () => void) => void; dialog: ReactNode } {
  const [pending, setPending] = useState<(() => void) | undefined>();
  const ask = (run: () => void) => {
    if (agreed.has(key(session, path))) run();
    else setPending(() => run);
  };
  const dialog = pending ? (
    <QuestionDialog
      title="打开工作区外的文件？"
      yes="打开"
      onNo={() => setPending(undefined)}
      onYes={() => {
        agreed.add(key(session, path));
        setPending(undefined);
        pending();
      }}
    >
      <p className="is-path">{path}</p>
    </QuestionDialog>
  ) : null;
  return { ask, dialog };
}
