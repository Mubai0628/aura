import type { AgentSubmissionView } from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { userMessage } from './user-message';

interface Props {
  sessionId: string;
  needsReview: boolean;
  onChanged: () => void;
  acknowledge: () => void;
  onAccepted: (text?: string) => void;
  restore: (text: string) => void;
}

/** Only the process that owns the sealed message can issue a retry. */
export function SubmissionRecovery({
  sessionId,
  needsReview,
  onChanged,
  acknowledge,
  onAccepted,
  restore,
}: Props) {
  const [entry, setEntry] = useState<AgentSubmissionView>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [tick, setTick] = useState(0);
  const generation = useRef(0);
  const latest = useRef({ onAccepted, onChanged, acknowledge, restore });
  useEffect(() => {
    latest.current = { onAccepted, onChanged, acknowledge, restore };
  });

  useEffect(() => {
    const inspect = window.aura?.v1.resolveAgentSubmission;
    if (!sessionId.startsWith('ses_') || !inspect) return;
    const id = ++generation.current;
    let active = true;
    void Promise.resolve()
      .then(() => (active ? inspect({ session_id: sessionId, action: 'inspect' }) : undefined))
      .then((result) => {
        if (!active || id !== generation.current || !result) return;
        if (!result.ok) throw result.error;
        setError(undefined);
        if (result.value.state === 'accepted') {
          setEntry(undefined);
          latest.current.onAccepted(result.value.text ?? undefined);
          latest.current.onChanged();
        } else setEntry(result.value.state === 'none' ? undefined : result.value);
      })
      .catch((reason: unknown) => {
        if (active && id === generation.current)
          setError(userMessage(reason, '未能核对发送结果。请检查连接后重试。'));
      });
    return () => {
      active = false;
    };
  }, [sessionId, needsReview, tick]);

  const resolve = async (action: 'retry' | 'discard') => {
    if (!entry?.token || busy) return;
    const id = ++generation.current;
    setBusy(true);
    setError(undefined);
    try {
      const response = await window.aura.v1.resolveAgentSubmission({
        session_id: sessionId,
        action,
        token: entry.token,
      });
      if (id !== generation.current) return;
      if (!response.ok) throw response.error;
      if (response.value.state === 'accepted') latest.current.onAccepted(entry.text ?? undefined);
      else if (response.value.state === 'none' && action === 'discard') {
        latest.current.acknowledge();
        if (entry.text) latest.current.restore(entry.text);
      } else {
        throw new Error('agent.submission_stale');
      }
      setEntry(undefined);
      latest.current.onChanged();
    } catch (reason) {
      if (id === generation.current)
        setError(userMessage(reason, '未能核对发送结果。草稿仍在，请刷新后再试。'));
    } finally {
      if (id === generation.current) setBusy(false);
    }
  };
  if (!needsReview && !entry && !error) return null;
  const retry = entry?.state === 'unaccepted';
  const refresh = () => {
    setTick((t) => t + 1);
    onChanged();
  };
  return (
    <div className="submission-recovery" role="status">
      <span>
        {error ??
          (retry
            ? '上条消息尚未受理'
            : entry?.state === 'reselect'
              ? '请重新选择文件或引用后发送'
              : '发送结果待核对，未自动重试。')}
      </span>
      {entry ? (
        <small title={entry.text ?? undefined}>
          {entry.text?.slice(0, 60)}
          {entry.attachment_count ? ' · ' + entry.attachment_count + ' 个附件' : ''}
        </small>
      ) : null}
      <button
        type="button"
        className="icon-button"
        aria-label="刷新历史与队列"
        title="刷新历史与队列"
        disabled={busy}
        onClick={refresh}
      >
        <AppIcon name="refresh" />
      </button>
      {retry && !error ? (
        <button type="button" disabled={busy} onClick={() => void resolve('retry')}>
          补交原消息
        </button>
      ) : null}
      {!error ? (
        <button
          type="button"
          disabled={busy}
          onClick={entry ? () => void resolve('discard') : acknowledge}
        >
          {entry ? '返回编辑' : '已核对，返回编辑'}
        </button>
      ) : null}
    </div>
  );
}
