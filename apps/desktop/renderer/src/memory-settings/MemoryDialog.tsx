import type { ReactNode } from 'react';
import { SmallDialog } from '../ui/SmallDialog';

/** A dialog of the memory page: a title, a way out and a body that scrolls. */
export function MemoryDialog({
  title,
  onClose,
  locked = false,
  children,
}: {
  title: string;
  onClose: () => void;
  /** Work under way has to finish before the dialog can close. */
  locked?: boolean;
  children: ReactNode;
}) {
  return (
    <SmallDialog className="memory-dialog" locked={locked} title={title} onClose={onClose}>
      <div className="memory-dialog-body">{children}</div>
    </SmallDialog>
  );
}
