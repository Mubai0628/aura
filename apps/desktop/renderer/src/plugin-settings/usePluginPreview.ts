import type { PluginPreview } from '@aura/contracts/generated';
import { useEffect, useState } from 'react';
import { userMessage } from '../agent-session/user-message';

const UNREAD = '没有读到这个插件；请刷新后重试。';

type Read = { key: string; preview?: PluginPreview; problem?: string };

/** What a plugin or its waiting update brings, read while it is shown and again when it changes. */
export function usePluginPreview(
  name: string,
  shown: 'current' | 'update' | undefined,
  fingerprint: string | null | undefined,
): { preview?: PluginPreview | undefined; problem?: string | undefined } {
  const [read, setRead] = useState<Read>();
  const key = JSON.stringify([name, shown, fingerprint]);
  useEffect(() => {
    if (shown === undefined) return;
    let live = true;
    const show = (next: Omit<Read, 'key'>) => {
      if (live) setRead({ ...next, key });
    };
    void window.aura.v1.previewPlugin({ name, pending: shown === 'update' }).then(
      (result) =>
        show(
          result.ok ? { preview: result.value } : { problem: userMessage(result.error, UNREAD) },
        ),
      (reason: unknown) => show({ problem: userMessage(reason, UNREAD) }),
    );
    return () => {
      live = false;
    };
  }, [key, name, shown]);
  return shown !== undefined && read?.key === key ? read : {};
}
