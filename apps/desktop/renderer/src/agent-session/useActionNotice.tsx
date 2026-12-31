import { useEffect, useId, useRef, useState, type RefObject } from 'react';
import { AppIcon } from '../app-icons';

const NOTICE_MS = 6_000;
type Action = { scope: string; message?: string; review?: boolean };

/** An action can lose the user's attention before its reply arrives. Dismiss
 * the pending notice as well, without cancelling or retrying the command. */
export function useActionNotice(scope: string, trigger: RefObject<HTMLButtonElement | null>) {
  const [action, setAction] = useState<Action>();
  const panel = useRef<HTMLSpanElement>(null);
  const id = useId();
  if (action && action.scope !== scope) setAction(undefined);

  function begin() {
    const request = { scope };
    setAction(request);
    return (message?: string, review = false) => {
      setAction((current) => {
        if (current !== request) return current;
        if (review) return { scope, review: true };
        return message ? { scope, message } : undefined;
      });
    };
  }

  useEffect(() => {
    // Once opened, an explicit review is modal and owns its own focus.
    if (!action || action.review) return;
    const notice = panel.current;
    const dismiss = () => setAction((current) => (current === action ? undefined : current));
    let timer: number | undefined;
    let hovering = false;
    const schedule = () => {
      window.clearTimeout(timer);
      if (notice && !hovering && !notice.contains(document.activeElement)) {
        timer = window.setTimeout(dismiss, NOTICE_MS);
      }
    };
    const enter = (event: PointerEvent) => {
      if (event.pointerType !== 'touch') {
        hovering = true;
        window.clearTimeout(timer);
      }
    };
    const leave = () => {
      hovering = false;
      schedule();
    };
    const outside = (event: Event) => {
      if (!(event.target instanceof Node)) return;
      if (!trigger.current?.contains(event.target) && !notice?.contains(event.target)) {
        dismiss();
      } else if (event.type === 'focusin') {
        schedule();
      }
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing) return;
      if (notice?.contains(document.activeElement)) trigger.current?.focus({ preventScroll: true });
      dismiss();
    };
    schedule();
    notice?.addEventListener('pointerenter', enter);
    notice?.addEventListener('pointerleave', leave);
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('focusin', outside, true);
    document.addEventListener('keydown', escape, true);
    window.addEventListener('blur', dismiss);
    return () => {
      window.clearTimeout(timer);
      notice?.removeEventListener('pointerenter', enter);
      notice?.removeEventListener('pointerleave', leave);
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('focusin', outside, true);
      document.removeEventListener('keydown', escape, true);
      window.removeEventListener('blur', dismiss);
    };
  }, [action, trigger]);

  const dismiss = () => setAction(undefined);
  const notice = action?.message ? (
    <span className="agent-action-notice" role="alert" ref={panel}>
      <span id={id}>{action.message}</span>
      <button
        type="button"
        className="agent-notice-close"
        aria-label="关闭提示"
        onClick={() => {
          dismiss();
          trigger.current?.focus({ preventScroll: true });
        }}
      >
        <AppIcon name="close" size={14} />
      </button>
    </span>
  ) : null;
  return {
    begin,
    dismiss,
    notice,
    review: action?.review === true,
    description: notice ? id : undefined,
  };
}
