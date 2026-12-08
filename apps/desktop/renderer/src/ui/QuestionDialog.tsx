import { useId, useRef, type ReactNode, type RefObject } from 'react';
import { AppIcon } from '../app-icons';
import { ModalDialog } from '../ModalDialog';
import './small-dialog.css';
import './question-dialog.css';

/**
 * A question the rest of Aura waits for: what is asked, what it means, and its two answers. A
 * question starts on its way out; with `typing`, the keyboard starts in its first field instead.
 */
export function QuestionDialog({
  title,
  yes,
  no = '取消',
  tone = 'plain',
  busy = false,
  ready = true,
  typing = false,
  error,
  layer = 'default',
  className = '',
  fallbackFocusRef,
  returnFocusRef,
  titleId,
  onNo,
  onYes,
  children,
}: {
  title: string;
  yes: string;
  no?: string | undefined;
  tone?: 'plain' | 'danger' | undefined;
  /** The answer is being carried out; the dialog stays until it is done. */
  busy?: boolean | undefined;
  /** Whether the question can be answered with yes now. */
  ready?: boolean | undefined;
  typing?: boolean | undefined;
  error?: string | undefined;
  layer?: 'confirmation' | 'default' | undefined;
  className?: string | undefined;
  fallbackFocusRef?: RefObject<HTMLElement | null> | undefined;
  returnFocusRef?: RefObject<HTMLElement | null> | undefined;
  titleId?: string | undefined;
  onNo: () => void;
  onYes: () => void;
  children?: ReactNode;
}) {
  const ownId = useId();
  const id = titleId ?? ownId;
  const cancel = useRef<HTMLButtonElement>(null);
  const close = () => {
    if (!busy) onNo();
  };
  return (
    <ModalDialog
      className={`small-dialog question-dialog ${className}`.trim()}
      fallbackFocusRef={fallbackFocusRef}
      initialFocusRef={typing ? undefined : cancel}
      layer={layer}
      returnFocusRef={returnFocusRef}
      titleId={id}
      onClose={close}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          event.stopPropagation();
          if (!busy && ready) onYes();
        }}
      >
        <h2 id={id}>
          {tone === 'danger' ? <AppIcon name="warning" /> : null}
          <span>{title}</span>
        </h2>
        <div className="question-dialog-body">
          {children}
          {error ? <p role="alert">{error}</p> : null}
        </div>
        <footer>
          <button ref={cancel} className="button" disabled={busy} type="button" onClick={close}>
            {no}
          </button>
          <button
            aria-busy={busy || undefined}
            className={`button ${tone === 'danger' ? 'is-danger' : 'is-primary'}`}
            disabled={busy || !ready}
            type="submit"
          >
            {yes}
          </button>
        </footer>
      </form>
    </ModalDialog>
  );
}
