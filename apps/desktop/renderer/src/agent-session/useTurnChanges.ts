import { useEffect, useRef, useState } from 'react';
import type {
  AgentChangePreview,
  AgentChangeRequest,
  AgentChangeRestore,
} from '@aura/contracts/generated';
import { answerMissing, failedAction, isConflict } from './failure-text';
import { canRestoreFile } from './turn-continuation';

function restoreFailure(cause: unknown): string {
  if (answerMissing(cause)) return '回退请求的结果还没有确认。请刷新文件状态，Aura 不会自动重试。';
  // The store wraps a refusal in agent.store_failed. Use the reason only to explain it.
  const error = cause as { code?: unknown; message?: unknown } | null;
  const message = typeof error?.message === 'string' ? error.message : '';
  const reason = (code: string) =>
    error?.code === code || message === code || message.endsWith(' ' + code);
  if (reason('agent.continue_unsettled'))
    return '仍有操作结果待核对，未开始回退；当前仅可查看改动。';
  if (reason('agent.continue_stale')) return '任务进度已更新，未开始回退。请查看最新进度后刷新。';
  if (reason('agent.file_restore_in_progress') || reason('checkpoint.busy'))
    return '另一项回退正在进行，请等它结束后刷新。';
  if (isConflict(cause) || reason('checkpoint.stale') || reason('checkpoint.conflict'))
    return '文件在预览后发生了变化。请刷新后再选择要回退的改动。';
  return failedAction(cause, '未能确认回退结果', '任务仍暂停，请刷新文件状态。');
}

export function useTurnChanges({
  session_id,
  turn_task_id,
  since_user_event_id,
}: AgentChangeRequest) {
  const [preview, setPreview] = useState<AgentChangePreview>();
  const [selection, select] = useState(new Set<string>());
  const [reading, setReading] = useState(true);
  const [invalidated, invalidate] = useState(false);
  const [notice, setNotice] = useState('');
  const [receipt, report] = useState('');
  const version = useRef(0);
  const pollInFlight = useRef(false);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    const current = ++version.current;
    void Promise.resolve()
      .then(() =>
        window.aura.v1.previewAgentChanges({
          session_id,
          turn_task_id,
          ...(since_user_event_id && { since_user_event_id }),
        }),
      )
      .then((result) => {
        if (version.current !== current) return;
        if (!result.ok) throw result.error;
        setPreview(result.value);
      })
      .catch((cause: unknown) => {
        if (version.current === current) {
          setNotice(failedAction(cause, '暂时无法读取改动', '请刷新文件状态。'));
        }
      })
      .finally(() => {
        if (version.current === current) setReading(false);
      });
    return () => {
      version.current += 1;
    };
  }, [session_id, turn_task_id, since_user_event_id, attempt]);

  const refresh = () => {
    setReading(true);
    invalidate(false);
    setNotice('');
    report('');
    select(new Set());
    setAttempt((previous) => previous + 1);
  };

  /** Silent background poll that updates status in-place without flashing a loading state. */
  const poll = () => {
    if (pollInFlight.current) return;
    pollInFlight.current = true;
    const current = version.current;
    void Promise.resolve()
      .then(() =>
        window.aura.v1.previewAgentChanges({
          session_id,
          turn_task_id,
          ...(since_user_event_id && { since_user_event_id }),
        }),
      )
      .then((result) => {
        if (version.current !== current) return;
        if (result.ok) setPreview(result.value);
      })
      .catch(() => {
        // Keep the last rendered preview on transient poll errors.
      })
      .finally(() => {
        pollInFlight.current = false;
      });
  };

  const rollback: string[] = [];
  const reapply: string[] = [];
  for (const entry of preview?.entries ?? []) {
    if (!selection.has(entry.path)) continue;
    if (canRestoreFile(entry)) rollback.push(entry.path);
    else if (!since_user_event_id && entry.can_reapply) reapply.push(entry.path);
  }

  async function write(direction: 'rollback' | 'reapply', checkTimeline: boolean) {
    if (!preview || reading || invalidated) return;
    const forward = direction === 'reapply';
    const paths = forward ? reapply : rollback;
    const [first, ...rest] = paths;
    if (!first || (checkTimeline && !preview.review)) return;
    const command: AgentChangeRestore = {
      session_id,
      turn_task_id,
      revision: preview.revision,
      ...(since_user_event_id && { since_user_event_id }),
      ...(forward && { reapply: true }),
      ...(checkTimeline &&
        preview.review && { confirmed_through: preview.review.confirmed_through }),
      paths: [first, ...rest],
    };
    const current = version.current;
    setNotice('');
    select(new Set());
    report('');
    try {
      const result = await window.aura.v1.restoreAgentChanges(command);
      if (version.current !== current) return;
      if (!result.ok) throw result.error;
      setPreview(result.value);
      const done = new Set(
        result.value.entries
          .filter((e) =>
            // A matching file alone can also appear as restored after a lost
            // receipt. Only a verified transition enables the reverse action.
            forward
              ? canRestoreFile(e) && e.kind !== 'interrupted'
              : e.kind === 'restored' && e.can_reapply,
          )
          .map((e) => e.path),
      );
      if (!paths.every((path) => done.has(path))) {
        setNotice('部分文件的更改还没有确认，请刷新文件状态。');
        return;
      }
      report((forward ? '已重新应用 ' : '已回退 ') + paths.length + ' 项');
      return result.value;
    } catch (cause) {
      if (version.current !== current) return;
      // An unanswered command may have changed files. Never reuse its selection.
      invalidate(true);
      setNotice(
        forward
          ? answerMissing(cause)
            ? '重新应用的结果还没有确认，请刷新文件状态。'
            : failedAction(cause, '未能重新应用改动', '请刷新后再选择。')
          : restoreFailure(cause),
      );
      return;
    }
  }

  return {
    preview,
    reading,
    invalidated,
    notice,
    receipt,
    selection,
    select,
    refresh,
    poll,
    write,
    rollbackCount: rollback.length,
    reapplyCount: reapply.length,
  };
}
