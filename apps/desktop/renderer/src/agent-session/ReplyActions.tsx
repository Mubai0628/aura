import type { AgentMessageTextSource } from '@aura/contracts/generated';
import { MessageActionsRef } from './message-action-distance';
import { useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { copyText } from '../clipboard';
import { ToolIcon } from '../tool-icon';
import { readWholeText } from './whole-text';
import './reply-actions.css';

/** Copy the complete original, including any pages outside the preview. */
export function ReplyActions({
  sessionId,
  source,
  totalBytes,
  onBranch,
  branching = false,
  what = 'reply',
  onEdit,
  editRef,
  noticeHost,
  children,
}: {
  sessionId: string;
  source: AgentMessageTextSource;
  totalBytes: number;
  /** Offered only where a branch can start: under a finished turn's answer. */
  onBranch?: (() => void) | undefined;
  branching?: boolean;
  /** A model's reply, or a user's message. */
  what?: 'reply' | 'message';
  onEdit?: (() => void) | null | undefined;
  editRef?: React.RefObject<HTMLButtonElement | null> | undefined;
  noticeHost?: HTMLElement | null | undefined;
  children?: ReactNode;
}) {
  const [copied, setCopied] = useState(false);
  const [failure, setFailure] = useState<string>();
  const shown = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(shown.current), []);
  const failed = what === 'message' ? '没能复制消息，请重试。' : '没能复制回复，请重试。';
  const copy = async () => {
    setFailure(undefined);
    let text: string;
    try {
      text = await readWholeText(sessionId, source, totalBytes);
    } catch {
      setFailure(failed);
      return;
    }
    const refused = await copyText(text, failed);
    if (refused) {
      setFailure(refused);
      return;
    }
    setCopied(true);
    window.clearTimeout(shown.current);
    shown.current = window.setTimeout(() => setCopied(false), 1600);
  };
  const copyLabel = copied ? '已复制' : what === 'message' ? '复制消息' : '复制';
  return (
    <div className="agent-reply-actions" ref={useContext(MessageActionsRef)}>
      <button
        aria-label={copyLabel}
        className="agent-reply-action"
        onClick={() => void copy()}
        title={copyLabel}
        type="button"
      >
        <ToolIcon name={copied ? 'check' : 'copy'} size={14} />
      </button>
      {onEdit !== undefined ? (
        <button
          aria-label="编辑消息"
          title="编辑消息"
          className="agent-reply-action"
          ref={editRef}
          type="button"
          disabled={!onEdit}
          onClick={onEdit ?? undefined}
        >
          <ToolIcon name="pencil" size={14} />
        </button>
      ) : null}
      {onBranch ? (
        <button
          aria-label="新建分支"
          className="agent-reply-action"
          disabled={branching}
          onClick={onBranch}
          title="新建分支：一个新会话，带着到这一轮为止的全部对话"
          type="button"
        >
          <ToolIcon name="git-branch" size={14} />
        </button>
      ) : null}
      {children}
      {failure
        ? (() => {
            const alert = (
              <span className="agent-reply-failure" role="alert">
                {failure}
              </span>
            );
            return noticeHost ? createPortal(alert, noticeHost) : alert;
          })()
        : null}
    </div>
  );
}

export function UserCopy({
  sessionId,
  eventId,
  totalBytes,
  onEdit,
  editRef,
}: {
  sessionId: string;
  eventId: string;
  onEdit?: (() => void) | null | undefined;
  editRef?: React.RefObject<HTMLButtonElement | null> | undefined;
  totalBytes: number;
}) {
  return (
    <div className="agent-user-actions">
      <ReplyActions
        sessionId={sessionId}
        source={{ kind: 'user', event_id: eventId }}
        totalBytes={totalBytes}
        what="message"
        onEdit={onEdit}
        editRef={editRef}
      />
    </div>
  );
}
