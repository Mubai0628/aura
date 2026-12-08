import { useEffect, useState } from 'react';
import type {
  MemoryStandingNote,
  MemoryStandingPage,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { PickList } from '../ui/PickList';
import type { useMemory } from './useMemory';

type Call = ReturnType<typeof useMemory>['call'];

/** The notes of a Vault that go with every conversation, and a way to stop that. */
export function StandingNotes({
  vault: { scope, workspace_id },
  call,
}: {
  vault: MemoryVaultRequest;
  call: Call;
}) {
  const [notes, setNotes] = useState<readonly MemoryStandingNote[]>([]);
  const [loading, setLoading] = useState(true);
  const [issue, setIssue] = useState('');
  const workspace = workspace_id ?? null;
  useEffect(() => {
    let open = true;
    const read = async () => {
      const found = new Map<string, MemoryStandingNote>();
      let after: MemoryStandingPage['after'] = null;
      try {
        do {
          const page: MemoryStandingPage = await call('memory.vault.standing.list', {
            vault: { scope, workspace_id: workspace },
            after,
          });
          if (!open) return;
          for (const note of page.notes) found.set(note.id, note);
          setNotes([...found.values()]);
          after = page.after ?? null;
        } while (after);
      } catch {
        if (open) setIssue('常驻笔记列表暂不可读。请检查 Vault 状态后重新打开。');
      }
      if (open) setLoading(false);
    };
    void read();
    return () => {
      open = false;
    };
  }, [call, scope, workspace]);

  const cancel = async (ids: readonly string[]) => {
    const done: string[] = [];
    setIssue('');
    for (const note of notes.filter((one) => ids.includes(one.id))) {
      try {
        await call('memory.vault.standing.set', {
          vault: { scope, workspace_id: workspace },
          id: note.id,
          expected_hash: note.hash,
          enabled: false,
        });
        done.push(note.id);
      } catch {
        setIssue('有笔记未确认更新，它可能已变化。请重新打开列表查看。');
      }
    }
    return {
      done,
      settle: () => setNotes((now) => now.filter((note) => !done.includes(note.id))),
    };
  };

  return (
    <>
      {issue ? <p role="alert">{issue}</p> : null}
      <PickList
        label="常驻笔记"
        noun="常驻笔记"
        loading={loading}
        rows={notes.map((note) => ({
          id: note.id,
          words: `${note.title} ${note.path}`,
          label: `${note.title} ${note.path}`,
          content: (
            <>
              <span className="is-wide" title={note.path}>
                {note.title}
              </span>
              {note.withheld_for_credentials ? (
                <em title="请检查这条笔记的 Markdown">疑似含凭据，未发送</em>
              ) : null}
              {note.status === 'superseded' ? (
                <em title="可在新笔记的详情里重新设为常驻">已被取代</em>
              ) : null}
            </>
          ),
        }))}
        actions={[{ name: '取消常驻', icon: <AppIcon name="close" />, run: cancel }]}
      />
    </>
  );
}
