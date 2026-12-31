import {
  useContext,
  useLayoutEffect,
  useImperativeHandle,
  type Ref,
  useId,
  useState,
  useRef,
  type ReactNode,
} from 'react';
import { Context, type Leave, type Move, type PendingSetting } from './setting-drafts';
import { ModalDialog } from '../ModalDialog';
import { useExitEditor } from '../installer/participants';
import './unsaved-settings.css';

export function SettingsBoundary({
  children,
  editor,
  leaveRef,
}: {
  leaveRef?: Ref<Leave> | undefined;
  children: ReactNode;
  editor?: PendingSetting | undefined;
}) {
  const parent = useContext(Context);
  const [nested] = useState(() => new Set<Leave>());
  const [failure, setFailure] = useState('');
  const [pending] = useState(() => new Map<string, PendingSetting>());
  const [prompt, setPrompt] = useState<{
    move: Move;
    names: string[];
    saving: boolean;
    blocked?: string | undefined;
  }>();
  const locked = useRef(false);
  const exit = useRef<((saved: boolean) => void) | undefined>(undefined);
  const title = useId();
  const drafts = () =>
    [...(editor ? [editor] : []), ...pending.values()].filter((item) =>
      typeof item.dirty === 'function' ? item.dirty() : item.dirty,
    );
  const save = async (items: PendingSetting[]) => {
    const ordered = [...pending.entries()].filter(([, item]) => items.includes(item));
    const keys: Array<string | undefined> = ordered.map(([key]) => key);
    if (editor && items.includes(editor)) keys.unshift(undefined);
    for (const [index, key] of keys.entries()) {
      // Multiple sections may share a revision. Use the next editor after
      // its predecessor's saved projection has reached React.
      if (index > 0) await new Promise<void>((done) => window.requestAnimationFrame(() => done()));
      const item = key === undefined ? editor : pending.get(key);
      if (!item) continue;
      if (item.blocked || (!item.automatic && item.busy)) return false;
      try {
        if (!(await item.save())) return false;
      } catch {
        setFailure('未能保存设置。请检查连接并重试。');
        return false;
      }
    }
    return true;
  };
  const leave = (move: Move, signal?: AbortSignal) => {
    if (locked.current || prompt) return;
    setFailure('');
    const changes = drafts();
    if (changes.some((i) => i.busy && !i.automatic && !i.blocked)) return;
    if (!changes.length) {
      move();
      return;
    }
    const ask = () => {
      if (signal?.aborted) return;
      setPrompt({
        move,
        names: changes.map((i) => i.name),
        saving: false,
        blocked: changes.find((i) => i.blocked)?.blocked,
      });
    };
    if (changes.some((i) => !i.automatic)) {
      ask();
      return;
    }
    locked.current = true;
    void save(changes)
      .then((ok) => {
        if (ok) move();
        else ask();
      }, ask)
      .finally(() => {
        locked.current = false;
      });
  };
  // A notification can change screens even with a native modal open.
  // Ask the innermost editor first, then the page it covers.
  const leaveAll: Leave = (move) => {
    const next = [...nested].reduce<Move>(
      (after, child) => () => child(after),
      () => leave(move),
    );
    next();
  };
  useLayoutEffect(() => {
    if (!parent) return;
    parent.nested.add(leaveAll);
    return () => {
      parent.nested.delete(leaveAll);
    };
  });
  useImperativeHandle(leaveRef, () => leaveAll);
  const resolve = async () => {
    if (!prompt || locked.current) return;
    locked.current = true;
    setPrompt({ ...prompt, saving: true });
    try {
      if (await save(drafts())) prompt.move();
      else exit.current?.(false);
    } finally {
      locked.current = false;
      setPrompt(undefined);
    }
  };
  const stay = () => {
    if (!locked.current) {
      exit.current?.(false);
      setPrompt(undefined);
    }
  };
  useExitEditor((signal) => {
    if (signal.aborted) return Promise.resolve('cancelled');
    if (
      locked.current ||
      prompt ||
      exit.current ||
      drafts().some((item) => item.busy && !item.automatic)
    )
      return Promise.resolve('editor');
    return new Promise((resolve) => {
      const abort = () => {
        if (!locked.current) setPrompt(undefined);
        finish(false);
      };
      const finish = (saved: boolean) => {
        if (exit.current !== finish) return;
        signal.removeEventListener('abort', abort);
        exit.current = undefined;
        resolve(saved ? 'ok' : 'editor');
      };
      exit.current = finish;
      signal.addEventListener('abort', abort, { once: true });
      leave(() => finish(true), signal);
    });
  });
  return (
    <Context.Provider value={{ pending, leave, nested }}>
      {children}
      {failure && !prompt ? (
        <p role="alert" className="pending-failure">
          {failure}
        </p>
      ) : null}
      {prompt ? (
        <ModalDialog
          titleId={title}
          className="pending-settings"
          layer="confirmation"
          onClose={stay}
        >
          <h2 id={title}>保存更改？</h2>
          <p>{[...new Set(prompt.names)].join('、')}有未保存的更改。</p>
          {prompt.blocked ? <p>{prompt.blocked}</p> : null}
          <div className="pending-actions">
            <button className="button" type="button" disabled={prompt.saving} onClick={stay}>
              继续编辑
            </button>
            <button
              className="button"
              type="button"
              disabled={prompt.saving}
              onClick={() => {
                for (const item of drafts()) item.discard?.();
                setPrompt(undefined);
                prompt.move();
              }}
            >
              舍弃
            </button>
            <button
              className="button is-primary"
              type="button"
              disabled={prompt.saving || !!prompt.blocked}
              onClick={() => void resolve()}
            >
              {prompt.saving ? '保存中…' : '保存并离开'}
            </button>
          </div>
        </ModalDialog>
      ) : null}
    </Context.Provider>
  );
}
