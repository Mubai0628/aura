import { useEffect, useRef, useState } from 'react';
import type { MemorySettingsSnapshot, NativeAssociationSettings } from '@aura/contracts/generated';

type Settings = MemorySettingsSnapshot['settings'];

export interface LiveSettings {
  /** What the switches show: the saved settings with what was just changed. */
  readonly settings: Settings;
  readonly set: (change: Partial<Settings>) => void;
  readonly setNative: (change: NativeAssociationSettings) => void;
}

/** A file that could not be read turns recall off rather than guessing that it was on. */
function settled({ settings, issue }: MemorySettingsSnapshot): Settings {
  return {
    ...settings,
    assist_recall: settings.assist_recall ?? !issue,
    global_auto_recall: settings.global_auto_recall ?? !issue,
  };
}

/**
 * Settings that are saved as they are changed. What was changed shows at once; one request is
 * under way at a time, and later changes go with the next. A refused change is taken back.
 */
export function useLiveSettings(
  snapshot: MemorySettingsSnapshot | undefined,
  busy: boolean,
  save: (settings: Settings) => Promise<boolean>,
): LiveSettings | undefined {
  const [change, setChange] = useState<Partial<Settings>>();
  const sending = useRef(false);
  useEffect(() => {
    if (!snapshot || !change || busy || sending.current) return;
    sending.current = true;
    void save({ ...settled(snapshot), ...change }).then((saved) => {
      sending.current = false;
      setChange((now) => (saved && now !== change ? { ...now } : undefined));
    });
  }, [snapshot, change, busy, save]);
  if (!snapshot) return undefined;
  const settings = { ...settled(snapshot), ...change };
  return {
    settings,
    set: (next) => setChange((now) => ({ ...now, ...next })),
    // The association block is left out until it is first set, so its defaults stay Core's.
    setNative: (next) =>
      setChange((now) => ({
        ...now,
        native_association: {
          ...(now?.native_association ?? snapshot.settings.native_association),
          ...next,
        },
      })),
  };
}
