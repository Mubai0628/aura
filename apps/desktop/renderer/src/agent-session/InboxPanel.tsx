import { ChosenSkillsLine } from '../composer-skills/SkillChoice';
import { MessageReferencesLine } from '../composer-references/MessageReferences';
import { ProgramWords } from '../composer-references/MessagePrograms';
import { referenceText } from '../composer-references/reference-text';
import type { AgentInboxAction, AgentInboxProjection } from '@aura/contracts/generated';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { MessageAttachments } from '../composer-attachments/MessageAttachments';
import { MarkdownBlocks } from '../markdown-body';
import { still } from '../motion/still';
import { ExpandIcon, ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { consumeQueueFlight, QUEUE_WAY_MS, recordAdditionFlight } from './message-flight';
import { isTransientIdleInbox, useSending } from './sending';
import { withoutQuoteMarks } from './quote-reply/quote-parts';
import { queuePauseMessage } from './user-message';
import { connectionCause, failedAction } from './failure-text';
import './dock-card.css';
import './inbox.css';

/** What each queue action is called in the sentence that says it did not take effect. */
const ACTION_NAMES: Record<AgentInboxAction['action'], string> = {
  edit: '修改',
  remove: '删除',
  append: '立即追加',
  revoke: '撤回',
  pause: '暂停',
  resume: '继续',
};

/** A queued message on one line: its words with the line breaks folded away. */
const oneLine = (text: string) => withoutQuoteMarks(text).replace(/\s+/gu, ' ').trim();

/**
 * A message sent while a task runs waits here; it can be appended to the running task at
 * once, edited or deleted. Its full text and materials open in place. An appended
 * message waits in the conversation instead (PendingAdditions).
 */
export function InboxPanel({
  inbox,
  activeTurn,
  onChanged,
}: {
  inbox: AgentInboxProjection;
  activeTurn: string | undefined;
  onChanged: () => void;
}) {
  const [editing, setEditing] = useState<string>();
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  // The message opened to be read in full.
  const [shown, setShown] = useState<string>();
  const mutate = async (action: AgentInboxAction) => {
    if (busy) return;
    setBusy(true);
    try {
      const result = await window.aura.v1.mutateAgentInbox({
        session_id: inbox.session_id,
        expected_revision: inbox.revision,
        action,
      });
      if (!result.ok) {
        const name = ACTION_NAMES[action.action];
        const changed =
          action.action === 'pause' || action.action === 'resume'
            ? '队列刚刚有了变化'
            : '队列刚刚有了变化（这条消息可能已经开始处理）';
        setError(
          failedAction(
            result.error,
            `这次${name}没有生效`,
            '队列保持原样；请按最新的队列再操作。',
            {
              conflict: `${changed}，这次${name}没有生效；请按最新的队列再操作。`,
            },
          ),
        );
        return;
      }
      setEditing(undefined);
      setError(undefined);
      onChanged();
    } catch (reason) {
      const cause = connectionCause(reason) ?? '与 Aura Core 的连接出了问题';
      setError(
        `这次${ACTION_NAMES[action.action]}的结果没有确认（${cause}），没有自动重发；请看最新的队列再决定。`,
      );
    } finally {
      setBusy(false);
    }
  };
  const queued = useMemo(
    () => inbox.messages.filter((message) => message.destination.lane !== 'addition'),
    [inbox.messages],
  );
  const sending = useSending(inbox.session_id);
  const suppressed = isTransientIdleInbox(inbox, activeTurn, sending);
  const listRef = useRef<HTMLOListElement>(null);
  const knownIdsRef = useRef<Set<string>>(new Set());
  const sessionRef = useRef(inbox.session_id);
  useLayoutEffect(() => {
    if (sessionRef.current !== inbox.session_id) {
      sessionRef.current = inbox.session_id;
      knownIdsRef.current = new Set();
    }
    if (suppressed) return;
    const known = knownIdsRef.current;
    const newIds: string[] = [];
    for (const message of queued) {
      if (!known.has(message.message_id)) {
        known.add(message.message_id);
        newIds.push(message.message_id);
      }
    }
    if (!newIds.length) return;
    const from = consumeQueueFlight(inbox.session_id);
    const list = listRef.current;
    if (!from || !list || still()) return;
    const targetId = newIds.at(-1);
    const item = Array.from(list.querySelectorAll<HTMLLIElement>('li')).find(
      (element) => element.dataset.inboxMessageId === targetId,
    );
    if (!item || typeof item.animate !== 'function') return;
    const row = item.querySelector<HTMLElement>('.agent-inbox-row');
    const preview = (row?.querySelector<HTMLElement>('.agent-inbox-preview') ??
      item) as HTMLElement;
    const rect = preview.getBoundingClientRect();
    item.animate(
      [
        { transform: `translateY(${from.y - rect.top}px)`, opacity: 0.35 },
        { transform: 'none', opacity: 1 },
      ],
      { duration: QUEUE_WAY_MS, easing: 'cubic-bezier(0.5, 0.05, 0.15, 1)', fill: 'backwards' },
    );
    if (row && typeof row.animate === 'function') {
      row.animate([{ transform: `translateX(${from.x - rect.left}px)` }, { transform: 'none' }], {
        duration: QUEUE_WAY_MS,
        easing: 'cubic-bezier(0.25, 0.6, 0.2, 1)',
        fill: 'backwards',
      });
    }
  }, [inbox.session_id, queued, suppressed]);
  const pauseMessage = inbox.pause_reason ? queuePauseMessage(inbox.pause_reason) : undefined;
  if (suppressed || (!queued.length && !inbox.pause_reason)) return null;
  return (
    <section className="dock-card agent-inbox" aria-label="消息队列">
      <header>
        <strong>
          {inbox.paused ? '下一轮已暂停' : '待处理'} · {queued.length}
        </strong>
        <div className="tile-actions">
          <Stone
            disabled={busy}
            label={inbox.paused ? '继续队列' : '暂停队列'}
            side="below"
            onClick={() => void mutate({ action: inbox.paused ? 'resume' : 'pause' })}
          >
            <ToolIcon name={inbox.paused ? 'play' : 'pause'} size={16} />
          </Stone>
        </div>
      </header>
      {pauseMessage ? (
        <p className="dock-card-error" role="alert">
          {pauseMessage}
        </p>
      ) : null}
      <ol ref={listRef}>
        {queued.map((message) => {
          const lane = '下一轮';
          const open = shown === message.message_id;
          return (
            <li
              key={message.message_id}
              data-inbox-message-id={message.message_id}
              data-open={open || undefined}
            >
              <div className="agent-inbox-row">
                {editing === message.message_id ? (
                  <form
                    className="agent-inbox-editor"
                    onSubmit={(event) => {
                      event.preventDefault();
                      void mutate({ action: 'edit', message_id: message.message_id, text });
                    }}
                  >
                    <textarea
                      aria-label="编辑排队消息"
                      // The editor opens to be typed in.
                      autoFocus
                      onChange={(event) => setText(event.target.value)}
                      rows={2}
                      value={text}
                    />
                    <span className="tile-actions">
                      <Stone submit disabled={busy || !text.trim()} label="保存">
                        <AppIcon name="check" />
                      </Stone>
                      <Stone label="放弃编辑" onClick={() => setEditing(undefined)}>
                        <AppIcon name="close" />
                      </Stone>
                    </span>
                  </form>
                ) : (
                  <>
                    <button
                      aria-expanded={open}
                      className="agent-inbox-text"
                      onClick={() => setShown(open ? undefined : message.message_id)}
                      title={open ? '收起' : '展开全文'}
                      type="button"
                    >
                      <ExpandIcon open={open} />
                      <span className="agent-inbox-preview">
                        <ProgramWords
                          text={[
                            oneLine(message.text),
                            message.attachments?.map((attachment) => attachment.name).join('、'),
                            message.references?.map(referenceText).join('、'),
                          ]
                            .filter(Boolean)
                            .join(' · ')}
                        />
                      </span>
                    </button>
                    <span className="sr-only">{lane}</span>
                    <span className="tile-actions">
                      <Stone
                        disabled={busy}
                        label="编辑"
                        onClick={() => {
                          setEditing(message.message_id);
                          setText(message.text);
                        }}
                      >
                        <ToolIcon name="pencil" size={16} />
                      </Stone>
                      {activeTurn ? (
                        // A message with chosen Skills starts a new turn; it cannot join this one.
                        <Stone
                          disabled={busy || Boolean(message.skills?.length)}
                          label="立即追加"
                          tip={message.skills?.length ? '带 Skill 的消息下一轮才用' : '立即追加'}
                          onClick={(event) => {
                            const preview = event.currentTarget
                              .closest('li')
                              ?.querySelector('.agent-inbox-preview');
                            if (preview) {
                              const rect = preview.getBoundingClientRect();
                              recordAdditionFlight(inbox.session_id, message.message_id, {
                                x: rect.left,
                                y: rect.top,
                              });
                            }
                            void mutate({
                              action: 'append',
                              message_id: message.message_id,
                              turn_task_id: activeTurn,
                            });
                          }}
                        >
                          <ToolIcon name="corner-down-right" size={16} />
                        </Stone>
                      ) : null}
                      <Stone
                        disabled={busy}
                        label="删除"
                        tone="danger"
                        onClick={() =>
                          void mutate({ action: 'remove', message_id: message.message_id })
                        }
                      >
                        <ToolIcon name="trash" size={16} />
                      </Stone>
                    </span>
                  </>
                )}
              </div>
              {open && editing !== message.message_id ? (
                <div className="agent-inbox-full">
                  <MessageAttachments
                    sessionId={inbox.session_id}
                    attachments={message.attachments ?? []}
                  />
                  <MarkdownBlocks className="agent-message-text" programs text={message.text} />
                  <MessageReferencesLine references={message.references} />
                  <ChosenSkillsLine skills={message.skills} />
                </div>
              ) : null}
            </li>
          );
        })}
      </ol>
      {error ? (
        <p className="dock-card-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}
