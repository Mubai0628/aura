import { useCallback, useEffect, useRef, useState } from 'react';
import {
  defaults,
  type SpeechApi,
  type SpeechStatus,
  type SpeechPreferences,
  type SpeechSave,
} from '../../../shared/speech';
import { usePendingSetting } from '../ui/setting-drafts';

const fields = (p: SpeechPreferences): SpeechPreferences => ({
  provider: p.provider,
  service: p.service ?? 'openai',
  idle: p.idle,
  clean: p.clean,
  model: p.model,
  endpoint: p.endpoint,
});
const same = (a: SpeechSave, b: SpeechPreferences) =>
  !a.key && !a.clearKey && JSON.stringify(fields(a)) === JSON.stringify(fields(b));

// Only discrete choices commit on change. Text and credentials commit as a
// whole on blur / Enter. Joining a pending commit prevents a second key write
// when leaving the page, even if the settings store has not answered yet.
export function useSpeechPreferences(api: SpeechApi | undefined) {
  const [status, setStatus] = useState<SpeechStatus>();
  const [form, setForm] = useState<SpeechSave>(defaults);
  const [error, setError] = useState<string>();
  const [saving, setSaving] = useState(false);
  const current = useRef<SpeechSave>(defaults);
  const stored = useRef<SpeechStatus | undefined>(undefined);
  const task = useRef<Promise<boolean> | undefined>(undefined);
  const queued = useRef<SpeechSave | undefined>(undefined);
  const save = (): Promise<boolean> => {
    if (!api || !stored.current) return Promise.resolve(false);
    // Only queue an explicit commit, never the live draft. For example, a
    // slow mode change can finish while a password is still being typed.
    if (!task.current && same(current.current, stored.current)) return Promise.resolve(true);
    queued.current = current.current;
    if (task.current) return task.current;
    setSaving(true);
    const write = async () => {
      while (queued.current && stored.current) {
        const request = queued.current;
        queued.current = undefined;
        if (!same(request, stored.current)) {
          const result = await api.save({
            ...request,
            key: request.key ?? '',
            clearKey: !!request.clearKey,
          });
          if (!result.ok) {
            if (queued.current && queued.current !== request) continue;
            setError(result.message);
            return false;
          }
          stored.current = result.value;
          setStatus(result.value);
        }
        if (queued.current === request) queued.current = undefined;
        setError(undefined);
        if (current.current === request) {
          current.current = fields(stored.current);
          setForm(current.current);
        }
      }
      return same(current.current, stored.current!);
    };
    task.current = write()
      .catch(() => {
        setError('语音设置未保存，请重试。');
        return false;
      })
      .finally(() => {
        task.current = undefined;
        queued.current = undefined;
        setSaving(false);
      });
    return task.current;
  };
  const refresh = useCallback(
    (next: SpeechStatus) =>
      setStatus((prev) =>
        prev ? { ...prev, installed: next.installed, downloading: next.downloading } : next,
      ),
    [],
  );
  const dirty = !!status && !same(form, status);
  usePendingSetting({
    name: '语音输入',
    dirty: dirty || saving,
    automatic: !error && !form.clearKey,
    save,
  });
  useEffect(() => {
    if (!api) return;
    let active = true;
    void api.status().then((result) => {
      if (!active) return;
      if (!result.ok) {
        setError(result.message);
        return;
      }
      stored.current = result.value;
      current.current = fields(result.value);
      setStatus(result.value);
      setForm(current.current);
    });
    return () => {
      active = false;
    };
  }, [api]);
  const update = (patch: Partial<SpeechSave>, commit = true) => {
    const next = { ...current.current, ...patch };
    // A credential draft belongs to the exact destination at entry, even
    // before the asynchronous write has returned a stored credential.
    if (next.endpoint !== current.current.endpoint || next.service !== current.current.service) {
      next.key = '';
      next.clearKey = false;
    }
    current.current = next;
    setForm(next);
    setError(undefined);
    if (
      commit &&
      (next.provider === 'local' ||
        next.service === 'deepseek' ||
        (next.endpoint.trim() && next.model.trim()))
    )
      void save();
  };
  return { status, form, update, error, setError, save, saving, refresh };
}
