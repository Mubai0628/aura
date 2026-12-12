import { createContext, useContext, useId, useLayoutEffect } from 'react';

export interface PendingSetting {
  name: string;
  dirty: boolean | (() => boolean);
  busy?: boolean;
  blocked?: string | undefined;
  automatic?: boolean;
  discard?: () => void;
  save: () => Promise<boolean>;
}

export type Move = () => void;
export type Leave = (move: Move) => void;
interface Guard {
  nested: Set<Leave>;
  pending: Map<string, PendingSetting>;
  leave: (move: Move) => void;
}
export const Context = createContext<Guard | null>(null);

// Register the actual editor and its existing validation / revision checks.
// No form serialization or credential values pass through the navigation UI.
export function usePendingSetting(setting: PendingSetting) {
  const guard = useContext(Context);
  const id = useId();
  useLayoutEffect(() => {
    if (!guard || setting.dirty === false) return;
    guard.pending.set(id, setting);
    return () => {
      guard.pending.delete(id);
    };
  }, [guard, id, setting]);
}
export function useSettingsLeave() {
  const guard = useContext(Context);
  return guard?.leave ?? ((move: Move) => move());
}
