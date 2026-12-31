import { MessageActionsRef } from './message-action-distance';
import type { AgentInboxProjection, AgentPendingMessage } from '@aura/contracts/generated';
import { useContext, useEffect, useRef, useState } from 'react';
import { copyText } from '../clipboard';
import { MessageAttachments } from '../composer-attachments/MessageAttachments';
import { MessageReferencesLine } from '../composer-references/MessageReferences';
import { MarkdownBlocks } from '../markdown-body';
import { ToolIcon } from '../tool-icon';
import { userMessage } from './user-message';
import { connectionCause, failedAction } from './failure-text';
import './pending-additions.css';

/**
 * What the user appended to the running task
 * waits at its end as their message until the model takes it at its next step. 撤回 puts it back
 * in the queue over the composer, for the next turn.
 */
export function PendingAdditions({
  inbox,
  turnTaskId,
  onChanged,
  adoptedIds,
  hiddenAdditionId,
}: {
  inbox: AgentInboxProjection;
  turnTaskId: string;
  onChanged: () => void;
  adoptedIds?: ReadonlySet<string> | undefined;
  hiddenAdditionId?: string | undefined;
}) {
  const waiting = inbox.messages.filter(
    (message) =>
      message.destination.lane === 'addition' &&
      message.destination.turn_task_id === turnTaskId &&
      !adoptedIds?.has(message.message_id),
  );
  return waiting.map((message) => (
    <PendingAddition
      key={message.message_id}
      inbox={inbox}
      message={message}
      onChanged={onChanged}
      flightHidden={hiddenAdditionId === message.message_id}
    />
  ));
}

function PendingAddition({
  inbox,
  message,
  onChanged,
  flightHidden = false,
}: {
  inbox: AgentInboxProjection;
  message: AgentPendingMessage;
  onChanged: () => void;
  flightHidden?: boolean | undefined;
}) {
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const [failure, setFailure] = useState<string>();
  const shown = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(shown.current), []);
  const copy = async () => {
    setFailure(undefined);
    const refused = await copyText(message.text, '没能复制消息，请重试。');
    if (refused) {
      setFailure(refused);
      return;
    }
    setCopied(true);
    window.clearTimeout(shown.current);
    shown.current = window.setTimeout(() => setCopied(false), 1600);
  };
  const revoke = async () => {
    if (busy) return;
    setBusy(true);
    setFailure(undefined);
    try {
      const result = await window.aura.v1.mutateAgentInbox({
        session_id: inbox.session_id,
        expected_revision: inbox.revision,
        action: { action: 'revoke', message_id: message.message_id },
      });
      if (!result.ok)
        setFailure(
          connectionCause(result.error)
            ? failedAction(
                result.error,
                '没能撤回',
                '这条消息可能仍会作为这一轮的输入；请看输入框上方的队列。',
              )
            : userMessage(
                result.error,
                '这条消息已经交给模型（或队列刚刚变化），没能撤回；它会作为这一轮的输入。',
              ),
        );
    } catch (reason) {
      const cause = connectionCause(reason) ?? '与 Aura Core 的连接出了问题';
      setFailure(
        `撤回的结果没有确认（${cause}），没有自动重发；请看输入框上方的队列，消息还在就可以再撤回。`,
      );
    } finally {
      setBusy(false);
      onChanged();
    }
  };
  const copyLabel = copied ? '已复制' : '复制消息';
  return (
    <article
      aria-label="追加信息"
      data-addition-id={message.message_id}
      className={
        flightHidden
          ? 'agent-user-message agent-steer-message agent-pending-addition agent-flight-hidden'
          : 'agent-user-message agent-steer-message agent-pending-addition'
      }
    >
      <span aria-label="等待模型接收" className="agent-pending-dots" role="status">
        <i />
        <i />
        <i />
      </span>
      <MessageAttachments sessionId={inbox.session_id} attachments={message.attachments ?? []} />
      {message.text ? (
        <MarkdownBlocks className="agent-message-text" programs text={message.text} />
      ) : null}
      <MessageReferencesLine references={message.references} />
      <div className="agent-user-actions">
        <div className="agent-reply-actions" ref={useContext(MessageActionsRef)}>
          {message.text ? (
            <button
              aria-label={copyLabel}
              className="agent-reply-action"
              onClick={() => void copy()}
              title={copyLabel}
              type="button"
            >
              <ToolIcon name={copied ? 'check' : 'copy'} size={14} />
            </button>
          ) : null}
          <button
            aria-label="撤回到队列"
            className="agent-reply-action"
            disabled={busy}
            onClick={() => void revoke()}
            title="撤回到队列"
            type="button"
          >
            <ToolIcon name="undo-2" size={14} />
          </button>
          {failure ? (
            <span className="agent-reply-failure" role="alert">
              {failure}
            </span>
          ) : null}
        </div>
      </div>
    </article>
  );
}
