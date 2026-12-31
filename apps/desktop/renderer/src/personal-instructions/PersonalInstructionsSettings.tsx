import { usePendingSetting } from '../ui/setting-drafts';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type {
  PersonalInstructionsIssue,
  PersonalInstructionsView,
} from '@aura/contracts/generated';
import type { MemoryApiV1 } from '../../../shared/memory-api';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { PageAlert, SettingsPage } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';
import {
  getCachedPersonalInstructions,
  sameInstructions,
  setCachedPersonalInstructions,
} from './instructions-cache';
import './personal-instructions.css';

const words = (issue: PersonalInstructionsIssue) => {
  switch (issue.kind) {
    case 'too_large':
      return `个人指令超过 ${issue.limit_bytes / 1024} KiB。缩短后才能用于请求。`;
    case 'secret':
      return `个人指令疑似含有凭据（${issue.credential_kind}）。请在外部编辑器中移除凭据，或保存一份干净的内容。`;
    case 'unreadable':
      return `个人指令暂不可读（${issue.reason}）。请检查文件和权限后重新载入。`;
  }
};

type Invoke = MemoryApiV1['invoke'];

/** 设置 → 个人指令: the user's AGENTS.md, edited in place. */
export function PersonalInstructionsSettings({ coreReady }: { coreReady: boolean }) {
  const [view, setView] = useState<PersonalInstructionsView | undefined>(() =>
    getCachedPersonalInstructions(window.aura?.v1.memory),
  );
  const [draft, setDraft] = useState(() => view?.content ?? '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [message, setMessage] = useState('');
  const [conflict, setConflict] = useState<'choose' | 'keep'>();
  const [asking, setAsking] = useState<'reload' | 'restore'>();
  const locked = useRef(false);
  const viewRef = useRef<PersonalInstructionsView | undefined>(view);
  const dirtyRef = useRef(false);
  const changed = view !== undefined && draft !== (view.content ?? '');
  useLayoutEffect(() => {
    viewRef.current = view;
    dirtyRef.current = changed;
  }, [changed, view]);
  const accept = useCallback((next: PersonalInstructionsView) => {
    setCachedPersonalInstructions(window.aura?.v1.memory, next);
    viewRef.current = next;
    dirtyRef.current = false;
    setView(next);
    setDraft(next.content ?? '');
    setConflict(undefined);
    setAsking(undefined);
  }, []);

  useEffect(() => {
    const api = window.aura?.v1.memory;
    if (!coreReady || !api) return;
    let current = true;
    void api.invoke('memory.instructions.get', {}).then(
      (result) => {
        if (!current) return;
        if (result.ok) {
          setCachedPersonalInstructions(api, result.value);
          if (dirtyRef.current) return;
          if (!sameInstructions(viewRef.current, result.value)) accept(result.value);
        } else {
          setError(result.error.message);
        }
      },
      () => {
        if (current) setError('个人指令读取失败，请重新载入。');
      },
    );
    return () => {
      current = false;
    };
  }, [accept, coreReady]);

  const run = async (work: (invoke: Invoke) => Promise<void | boolean>) => {
    const api = window.aura?.v1.memory;
    if (!coreReady || !api || locked.current) return;
    locked.current = true;
    setBusy(true);
    setError('');
    setMessage('');
    try {
      return await work(api.invoke);
    } catch {
      setError('无法确认个人指令操作的结果。请重新载入核对文件。');
    } finally {
      locked.current = false;
      setBusy(false);
    }
  };

  const reload = () =>
    run(async (invoke) => {
      setAsking(undefined);
      const result = await invoke('memory.instructions.get', {});
      if (result.ok) accept(result.value);
      else setError(result.error.message);
    });
  const change = (restore: boolean) =>
    run(async (invoke) => {
      if (!view?.can_edit || conflict || (restore ? !view.previous_hash : !changed)) return false;
      const result =
        restore && view.previous_hash
          ? await invoke('memory.instructions.restore', {
              expected_hash: view.hash ?? null,
              previous_hash: view.previous_hash,
            })
          : await invoke('memory.instructions.save', {
              expected_hash: view.hash ?? null,
              content: draft,
            });
      setAsking(undefined);
      if (result.ok) {
        accept(result.value);
        setMessage(restore ? '已恢复上一次保存的个人指令。' : '个人指令已保存。');
        return true;
      } else if (result.error.code === 'personal_instructions.conflict') {
        setConflict('choose');
      } else {
        setError(result.error.message);
      }
      return false;
    });
  const openDirectory = () =>
    run(async (invoke) => {
      const result = await invoke('memory.instructions.open_directory', {});
      if (result.ok && result.value.completed) setMessage(result.value.message);
      else setError(result.ok ? result.value.message : result.error.message);
    });
  const unavailable = !coreReady || busy;
  usePendingSetting({
    name: '个人指令',
    dirty: changed,
    busy,
    blocked: conflict
      ? '请先处理个人指令的版本冲突。'
      : !coreReady
        ? 'Aura Core 还没有就绪。'
        : undefined,
    save: async () => (await change(false)) === true,
  });
  const ASKS = {
    reload: {
      question: '放弃没保存的编辑？',
      yes: '放弃并重新载入',
      about: undefined,
      run: reload,
    },
    restore: {
      question: '换回上一次保存的内容？',
      yes: '恢复',
      about: '数据文件夹里的 AGENTS.md 和这里的编辑都会被换掉。',
      run: () => change(true),
    },
  } as const;
  const question = ASKS[asking ?? 'restore'];
  const said = error || (view?.issue ? words(view.issue) : '');
  return (
    <SettingsPage
      className="personal-instructions"
      said={message ? { alert: false, text: message } : undefined}
      title="个人指令"
      asking={asking !== undefined}
      ask={
        <Ask
          about={question.about}
          busy={busy}
          question={question.question}
          yes={question.yes}
          onNo={() => setAsking(undefined)}
          onYes={() => void question.run()}
        />
      }
      actions={
        <>
          <Stone disabled={unavailable} label="打开文件夹" onClick={() => void openDirectory()}>
            <ToolIcon name="folder-open" size={16} />
          </Stone>
          <Stone
            disabled={unavailable}
            label="重新载入"
            onClick={() => (changed && !conflict ? setAsking('reload') : void reload())}
          >
            <AppIcon name="refresh" />
          </Stone>
          <Stone
            disabled={unavailable || !view?.previous_hash || !!conflict}
            label="恢复上一次保存"
            onClick={() => setAsking('restore')}
          >
            <ToolIcon name="undo-2" size={16} />
          </Stone>
          <Stone
            busy={busy}
            disabled={unavailable || !view?.can_edit || !!conflict || !changed}
            label="保存"
            tone="ink"
            onClick={() => void change(false)}
          >
            <AppIcon name="check" />
          </Stone>
        </>
      }
    >
      {coreReady ? null : (
        <p className="page-note" role="status">
          Aura Core 还没有就绪，现在不能编辑。
        </p>
      )}
      <textarea
        aria-busy={busy}
        aria-label="AGENTS.md"
        className="page-editor"
        disabled={unavailable || !view?.can_edit}
        spellCheck={false}
        value={draft}
        onChange={(event) => {
          const nextDraft = event.currentTarget.value;
          dirtyRef.current =
            viewRef.current !== undefined && nextDraft !== (viewRef.current.content ?? '');
          setDraft(nextDraft);
        }}
        onKeyDown={(event) => {
          if (!event.ctrlKey || event.key.toLowerCase() !== 's') return;
          event.preventDefault();
          void change(false);
        }}
      />
      {conflict ? (
        <PageAlert>
          {conflict === 'choose'
            ? 'AGENTS.md 在外部有改动，重新载入会换掉这里的编辑。'
            : '编辑还在。先复制出来，再重新载入并合并。'}
          {conflict === 'choose' ? (
            <button type="button" className="button is-small" onClick={() => setConflict('keep')}>
              保留编辑
            </button>
          ) : null}
        </PageAlert>
      ) : null}
      {said ? <PageAlert>{said}</PageAlert> : null}
    </SettingsPage>
  );
}
