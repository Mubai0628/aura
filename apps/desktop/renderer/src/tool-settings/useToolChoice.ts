import { useEffect, useRef, useState } from 'react';
import type { ConfigurationOwner, ConfigurationUpdate } from './useAgentConfiguration';

type Change = { readonly restore: true } | { readonly tools: ReadonlyMap<string, boolean> };

const withChange = (fixed: readonly string[], tools: ReadonlyMap<string, boolean>): string[] => {
  const next = new Set(fixed);
  for (const [id, on] of tools) {
    if (on) next.add(id);
    else next.delete(id);
  }
  return [...next].sort();
};

/**
 * Which tools every session starts with, saved as they are switched. A switch shows its new
 * position at once; one request is under way at a time and later switches go with the next. A
 * refused change is taken back, with the reason.
 */
export function useToolChoice({ view, busy, commit }: ConfigurationOwner) {
  const [change, setChange] = useState<Change>();
  const [error, setError] = useState<string>();
  const sending = useRef(false);
  useEffect(() => {
    if (view === undefined || change === undefined || busy || sending.current) return;
    sending.current = true;
    const update: ConfigurationUpdate =
      'restore' in change
        ? { use_recommended_fixed_tool_ids: true }
        : { fixed_tool_ids: withChange(view.fixed_tool_ids, change.tools) };
    void commit(update).then((outcome) => {
      sending.current = false;
      setError(outcome.error);
      setChange((now) => (outcome.error === undefined && now !== change ? now : undefined));
    });
  }, [view, change, busy, commit]);
  const fixed = view?.fixed_tool_ids ?? [];
  return {
    fixed: change && 'tools' in change ? withChange(fixed, change.tools) : fixed,
    restoring: change !== undefined && 'restore' in change,
    error,
    toggle: (id: string, on: boolean) =>
      setChange((now) => ({
        tools: new Map(now && 'tools' in now ? now.tools : undefined).set(id, on),
      })),
    /** Core holds the recommended list, so nothing here is sent in its place. */
    restore: () => setChange({ restore: true }),
  };
}
