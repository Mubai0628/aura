import { useId, type ReactNode, type RefObject } from 'react';
import { SettingsBoundary } from './unsaved-settings';
import { type PendingSetting, useSettingsLeave } from './setting-drafts';
import { AppIcon } from '../app-icons';
import { ModalDialog } from '../ModalDialog';
import { Done, type Notice } from './SettingsPage';
import { Stone } from './Stone';
import { Wipe } from './Wipe';
import './small-dialog.css';

/** A small dialog: one line with its title and buttons, and a body that scrolls. */
interface DialogProps {
  title: string;
  /** The title is the name of a thing, not Aura's own words. */
  named?: boolean | undefined;
  /** Stands in place of the title, such as a field with the name. */
  heading?: ReactNode;
  actions?: ReactNode;
  /** The question about one of its actions, asked over the first line while `asking`. */
  ask?: ReactNode;
  asking?: boolean | undefined;
  /** What the last action in it came to. */
  said?: Notice | undefined;
  /** Work under way has to finish before the dialog can close. */
  locked?: boolean | undefined;
  /** For a dialog that stays mounted while it is closed. */
  open?: boolean | undefined;
  className?: string | undefined;
  /** Takes the keyboard when the dialog closes and what opened it is gone. */
  fallbackFocusRef?: RefObject<HTMLElement | null> | undefined;
  onClose: () => void;
  children: ReactNode;
}
export function SmallDialog({
  editor,
  ...props
}: DialogProps & { editor?: PendingSetting | undefined }) {
  return (
    <SettingsBoundary editor={editor}>
      <DialogBody {...props} />
    </SettingsBoundary>
  );
}

function DialogBody({
  title,
  named = false,
  heading,
  actions,
  ask,
  asking = false,
  said,
  locked = false,
  open = true,
  className = '',
  fallbackFocusRef,
  onClose,
  children,
}: DialogProps) {
  const leave = useSettingsLeave();
  const titleId = useId();
  const close = () => {
    if (!locked) leave(onClose);
  };
  return (
    <ModalDialog
      className={`small-dialog ${className}`.trim()}
      fallbackFocusRef={fallbackFocusRef}
      open={open}
      titleId={titleId}
      onClose={close}
    >
      <Wipe over={asking} other={ask}>
        <header className="small-dialog-head">
          <h2 className={heading ? 'sr-only' : named ? 'is-name' : undefined} id={titleId}>
            {title}
          </h2>
          {heading}
          <Done said={said} />
          <div className="tile-actions">
            {actions}
            <Stone disabled={locked} label="关闭" side="below" onClick={close}>
              <AppIcon name="close" />
            </Stone>
          </div>
        </header>
      </Wipe>
      <div className="small-dialog-body">
        {said?.alert ? <p role="alert">{said.text}</p> : null}
        {children}
      </div>
    </ModalDialog>
  );
}
