import { useLayoutEffect, type ReactNode, type RefObject } from 'react';
import { QuestionDialog } from './ui/QuestionDialog';

interface ConfirmationDialogProps {
  busy: boolean;
  cancelLabel?: string;
  confirmLabel: string;
  description: string;
  /** Shown under the description, such as a list of what the action covers. */
  details?: ReactNode;
  fallbackFocusRef?: RefObject<HTMLElement | null> | undefined;
  onCancel: () => void;
  onConfirm: () => void;
  returnFocusRef?: RefObject<HTMLElement | null> | undefined;
  title: string;
  titleId: string;
}

/** A question about something that cannot simply be undone; everything else waits for it. */
export function ConfirmationDialog({
  busy,
  cancelLabel,
  confirmLabel,
  description,
  details,
  fallbackFocusRef,
  onCancel,
  onConfirm,
  returnFocusRef,
  title,
  titleId,
}: ConfirmationDialogProps) {
  useLayoutEffect(() => {
    const applicationRoot = document.querySelector<HTMLElement>('#root');
    if (applicationRoot === null) return;
    const previousAriaHidden = applicationRoot.getAttribute('aria-hidden');
    const previousInert = applicationRoot.inert;
    applicationRoot.inert = true;
    applicationRoot.setAttribute('aria-hidden', 'true');
    return () => {
      applicationRoot.inert = previousInert;
      if (previousAriaHidden === null) applicationRoot.removeAttribute('aria-hidden');
      else applicationRoot.setAttribute('aria-hidden', previousAriaHidden);
    };
  }, []);

  return (
    <QuestionDialog
      busy={busy}
      fallbackFocusRef={fallbackFocusRef}
      layer="confirmation"
      no={cancelLabel}
      returnFocusRef={returnFocusRef}
      title={title}
      titleId={titleId}
      tone="danger"
      yes={confirmLabel}
      onNo={onCancel}
      onYes={onConfirm}
    >
      <p>{description}</p>
      {details}
    </QuestionDialog>
  );
}
