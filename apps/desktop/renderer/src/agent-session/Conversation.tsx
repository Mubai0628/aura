import { turnFailureMessage } from './turn-failure';
import { userMessage } from './user-message';
import { failedAction } from './failure-text';
import { useUiSettings } from '../ui-settings-store';
import { agentDiagnosticIdentity } from './diagnostic-identity';
import type {
  AgentInboxProjection,
  AgentSessionProjection,
  AgentTurnView,
  AgentToolActivityEntry,
} from '@aura/contracts/generated';
import type { RefObject } from 'react';
import { Fragment, memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { isUnconfirmedCommandOutcome } from '../../../shared/ipc-request-failure';
import { BranchDialog } from './BranchDialog';
import { BranchCopying } from './BranchCopying';
import { BranchOrigin } from './BranchOrigin';
import { HistorySentinel } from './HistorySentinel';
import { HookTurnSummary } from './HookTurnSummary';
import { MessageText } from './MessageText';
import { pageCacheKey, queueId, utf8Bytes, writePageCache } from './message-text-cache';
import { PlanCard } from './PlanCard';
import { ReplyActions } from './ReplyActions';
import { MessageEdits, UserMessage } from './UserMessage';
import { MessageActionsRef, useMessageActions } from './message-action-distance';
import { TurnProcess } from './TurnProcess';
import { PendingAdditions } from './PendingAdditions';
import { SendingMessage } from './SendingMessage';
import { endSending, shownIn, useSending, type Sending } from './sending';
import { isFlightPlayed } from './message-flight';
import { useMessageFlight } from './useMessageFlight';
import { still } from '../motion/still';
import { useConversationScroll } from './useConversationScroll';
import { useHistoryAnchor } from './useHistoryAnchor';
import { NEWEST_TURNS } from './useAgentSession';
import { useTurnChoice } from './turn-choices';
import { ToolRecordReads, useToolCallDirectory } from './useToolCallDirectory';
import { latestToolCompletion } from './tool-completion';
import { TurnMemorySummary } from './TurnMemorySummary';
import { TurnSummary } from './TurnSummary';
import { AppIcon } from '../app-icons';
import { AutoContinuedNote, ContinueButton, CompletedChanges } from './TurnContinuation';
import { continuationHeads } from './turn-continuation';
import { terminalTurn } from './turn-state';
import { QuoteReply } from './quote-reply/QuoteReply';
import type { BranchMade } from './branch';

const EMPTY_LOADED_IDS: ReadonlySet<string> = new Set();
const uncertainRelated = new Set<string>();

function seedSendingTextCache(
  sessionId: string | undefined,
  projection: AgentSessionProjection | undefined,
  sending: Sending | undefined,
): void {
  if (!sessionId || !projection || !sending || projection.session_id !== sessionId) return;
  const last = projection.turns.at(-1);
  if (!last) return;
  const isNewTurn =
    sending.afterTurnId === undefined || last.turn.turn_task_id !== sending.afterTurnId;
  if (!isNewTurn) return;
  const fullBytes = utf8Bytes(sending.text);
  for (const msg of last.user_messages) {
    if (
      msg.sealed_revision &&
      msg.total_bytes === fullBytes &&
      msg.total_bytes > utf8Bytes(msg.text) &&
      sending.text.startsWith(msg.text)
    ) {
      const id = queueId(sessionId, { kind: 'user', event_id: msg.event_id });
      writePageCache(pageCacheKey(id, msg.sealed_revision, msg.total_bytes), sending.text);
    }
  }
}

export const Conversation = memo(function ConversationInner({
  sessionId,
  projection,
  latestTurn,
  viewportRef,
  viewportElement,
  flightHost,
  onChanged,
  onWatchTurnMemory,
  loading,
  error,
  loadOlder,
  loadNewer,
  hasNewerTurns = false,
  newerCursor = null,
  jumpToLatest,
  totalTurnsCount,
  windowStart = 0,
  loadTurnOlder,
  dynamicallyLoadedSteps = EMPTY_LOADED_IDS,
  dynamicallyLoadedUsers = EMPTY_LOADED_IDS,
  onToolCompleted,
  title = '',
  onBranched,
  onOpenSession,
  readOnly = false,
}: {
  /** The conversation shown, also while its projection loads. */
  sessionId?: string | undefined;
  projection: AgentSessionProjection | undefined;
  /** The true latest turn even when the mounted viewport window is scrolled into history. */
  latestTurn?: AgentTurnView | undefined;
  viewportRef: RefObject<HTMLDivElement | null>;
  /** Reactive viewport DOM node so mount layout effects run once an ancestor ref attaches. */
  viewportElement?: HTMLDivElement | null | undefined;
  /** Overlay host positioned above the floating composer dock for send flight animations. */
  flightHost?: HTMLDivElement | null | undefined;
  onChanged: () => void;
  onWatchTurnMemory?: ((turnTaskId: string) => void) | undefined;
  loading: boolean;
  error: string | undefined;
  loadOlder: (beforeCommit?: () => void) => Promise<boolean | undefined>;
  loadNewer?: ((beforeCommit?: () => void) => Promise<boolean | undefined>) | undefined;
  hasNewerTurns?: boolean | undefined;
  newerCursor?: string | null | undefined;
  jumpToLatest?: (() => void) | undefined;
  totalTurnsCount?: number | undefined;
  windowStart?: number | undefined;
  loadTurnOlder: (id: string, beforeCommit?: () => void) => Promise<boolean | undefined>;
  /** Model step IDs prepended via `loadTurnOlder` (never persisted to disk). */
  dynamicallyLoadedSteps?: ReadonlySet<string> | undefined;
  /** User event IDs prepended via `loadTurnOlder` (never persisted to disk). */
  dynamicallyLoadedUsers?: ReadonlySet<string> | undefined;
  onToolCompleted?: ((key: string) => void) | undefined;
  /** This conversation's title, named in the branch dialog. */
  title?: string | undefined;
  /** A branch was made; the caller opens it. Without it no turn offers 新建分支. */
  onBranched?: ((made: BranchMade) => void) | undefined;
  /** Opens another conversation; `false` when it no longer exists. */
  onOpenSession?: ((sessionId: string) => boolean) | undefined;
  /** Shown, not steered: nothing here continues, implements, sends, withdraws or quotes. */
  readOnly?: boolean;
}) {
  const [branchTurn, setBranchTurn] = useState<string>();
  const messagesRef = useRef<HTMLDivElement>(null);
  const actionRef = useMessageActions(viewportRef, messagesRef);
  // A message just sent shows here until the projection has it.
  const shownSession = sessionId ?? projection?.session_id;
  const sending = useSending(shownSession);
  useMemo(() => {
    seedSendingTextCache(shownSession, projection, sending);
  }, [shownSession, projection, sending]);
  const arrived =
    sending !== undefined &&
    projection?.session_id === shownSession &&
    shownIn(projection, sending);
  useEffect(() => {
    if (sending && hasNewerTurns && jumpToLatest) {
      jumpToLatest();
    }
  }, [sending, hasNewerTurns, jumpToLatest]);
  useEffect(() => {
    if (arrived && sending?.accepted && shownSession) endSending(shownSession);
  }, [arrived, sending, shownSession]);
  const last = latestTurn ?? projection?.turns.at(-1);
  const candidates = useMemo(() => continuationHeads(projection?.turns ?? []), [projection?.turns]);
  const step = last?.assistant_messages.at(-1);
  // A message appended to the running task appears at its end too.
  const appended = (projection?.inbox?.messages ?? []).filter(
    (message) => message.destination.lane === 'addition',
  ).length;
  const contentVersion = `${last?.turn.turn_task_id}:${last?.user_messages.length}:${last?.turn.revision}:${step?.model_step_id}:${step?.stream_sequence}:${step?.partial}:${appended}:${sending && !arrived ? 'sending' : ''}`;
  // Resolve all visible calls, including earlier pages of a long task.
  const visibleCallIds = useMemo(
    () =>
      (projection?.turns ?? []).flatMap((item) =>
        item.assistant_messages.flatMap((message) => message.tool_call_ids),
      ),
    [projection?.turns],
  );
  const toolDirectory = useToolCallDirectory(
    projection?.session_id,
    projection?.runtime_instance_id,
    visibleCallIds,
    `${last?.turn.turn_task_id ?? ''}:${last?.turn.revision ?? ''}:${last?.turn.state.state ?? ''}`,
    !projection?.active,
  );
  const toolCalls = toolDirectory.calls;
  const toolReadsValue = useMemo(
    () => ({ unreadable: toolDirectory.unreadable, missing: toolDirectory.missing }),
    [toolDirectory.unreadable, toolDirectory.missing],
  );
  const completed = useMemo(() => latestToolCompletion(toolCalls), [toolCalls]);
  useEffect(() => {
    if (completed) onToolCompleted?.(completed);
  }, [completed, onToolCompleted]);
  const flightPending = Boolean(sending?.flight && !isFlightPlayed(sending.flight.id) && !still());
  const { isFollowing, syncScrollMetrics, stopFollowing, stopForEdit, hasNew, away, follow } =
    useConversationScroll(
      viewportRef,
      projection?.session_id ?? '',
      projection?.runtime_instance_id,
      contentVersion,
      flightPending,
      hasNewerTurns,
      jumpToLatest,
      viewportElement,
    );
  const flight = useMessageFlight({
    sessionId: shownSession,
    sending,
    projection,
    messagesRef,
    flightHost,
    onFollow: follow,
    isFollowing,
  });
  const { anchored, clearLiveAnchor } = useHistoryAnchor({
    viewportRef,
    viewportElement,
    messagesRef,
    turns: projection?.turns,
    isFollowing,
    stopFollowing,
    syncScrollMetrics,
  });
  const stopForFold = useCallback(() => {
    stopForEdit();
    clearLiveAnchor();
  }, [stopForEdit, clearLiveAnchor]);
  const onLoadOlder = useMemo(() => anchored(loadOlder), [anchored, loadOlder]);
  const onLoadNewer = useMemo(
    () => (loadNewer ? anchored(loadNewer) : undefined),
    [anchored, loadNewer],
  );
  const onLoadTurnOlder = useCallback(
    (turnId: string) => anchored((beforeCommit) => loadTurnOlder(turnId, beforeCommit), { turnId }),
    [anchored, loadTurnOlder],
  );
  const onBranchTurn = useCallback((turnId: string) => setBranchTurn(turnId), []);
  const canBranch = !readOnly && Boolean(onBranched);
  const effectiveTotalTurns = totalTurnsCount ?? projection?.turns.length ?? 0;
  const recentStart = Math.max(0, effectiveTotalTurns - NEWEST_TURNS);
  return (
    <div
      className="agent-conversation"
      aria-label="会话消息"
      data-session-id={projection?.session_id}
      ref={messagesRef}
    >
      {loading && !sending ? <p role="status">正在加载会话…</p> : null}
      {error ? <p role="alert">{userMessage(error)}</p> : null}
      {!readOnly && !loading && !error && !projection?.turns.length && !sending ? (
        <div className="agent-empty">
          <h3>开始一个新任务</h3>
          <p>选择模型，输入你的需求。</p>
        </div>
      ) : null}
      {projection?.branch_copying ? <BranchCopying copying={projection.branch_copying} /> : null}
      {projection?.next_before_turn_task_id ? (
        <HistorySentinel
          cursor={projection.next_before_turn_task_id}
          label="更早的消息"
          onLoad={onLoadOlder}
          root={viewportRef}
        />
      ) : null}
      {projection?.branch_origin?.before_user_event_id &&
      projection.branch_origin.turn_number === 1 &&
      !projection.next_before_turn_task_id ? (
        <BranchOrigin origin={projection.branch_origin} onOpenSource={onOpenSession} />
      ) : null}
      <MessageActionsRef.Provider value={actionRef}>
        <MessageEdits
          key={shownSession}
          session={projection?.session_id ?? ''}
          stopFollowing={stopForFold}
          onBranched={
            readOnly || !!projection?.branch_copying || shownSession !== projection?.session_id
              ? undefined
              : onBranched
          }
        >
          <ToolRecordReads.Provider value={toolReadsValue}>
            {projection?.turns.map((item, index) => (
              <Fragment key={item.turn.turn_task_id}>
                <Turn
                  item={item}
                  canBranch={canBranch}
                  onBranchTurn={onBranchTurn}
                  toolCalls={toolCalls}
                  viewportRef={viewportRef}
                  onLoadTurnOlder={onLoadTurnOlder}
                  awaitingContext={
                    projection.active?.run.state.state === 'awaiting_context_remediation' &&
                    projection.active.run.agent_run_id === item.turn.agent_run_id
                  }
                  idle={!projection.active}
                  earlier={windowStart + index !== effectiveTotalTurns - 1}
                  recent={windowStart + index >= recentStart}
                  dynamicallyLoadedSteps={dynamicallyLoadedSteps}
                  dynamicallyLoadedUsers={dynamicallyLoadedUsers}
                  candidate={candidates.has(item.turn.turn_task_id)}
                  inbox={readOnly ? undefined : projection.inbox}
                  onChanged={onChanged}
                  onWatchTurnMemory={onWatchTurnMemory}
                  readOnly={readOnly}
                  hiddenUserMessage={flight.hiddenTurnId === item.turn.turn_task_id}
                  hiddenAdditionId={flight.hiddenAdditionId}
                  onStopFollowing={stopForFold}
                />
                {/* The line between what a branch carried and its own turns. */}
                {item.imported &&
                !projection.turns[index + 1]?.imported &&
                projection.branch_origin ? (
                  <BranchOrigin origin={projection.branch_origin} onOpenSource={onOpenSession} />
                ) : null}
              </Fragment>
            ))}
          </ToolRecordReads.Provider>
        </MessageEdits>
      </MessageActionsRef.Provider>
      {hasNewerTurns && newerCursor && onLoadNewer ? (
        <HistorySentinel
          cursor={newerCursor}
          direction="newer"
          label="更新的消息"
          onLoad={onLoadNewer}
          root={viewportRef}
        />
      ) : null}
      {sending && !arrived ? (
        <SendingMessage sending={sending} hidden={flight.sendingHidden} />
      ) : null}
      {flight.flightLayer}
      {branchTurn && projection && onBranched ? (
        <BranchDialog
          sessionId={projection.session_id}
          title={title}
          turnTaskId={branchTurn}
          onBranched={(made) => {
            setBranchTurn(undefined);
            onBranched(made);
          }}
          onClose={() => setBranchTurn(undefined)}
        />
      ) : null}
      {shownSession && !readOnly ? (
        <QuoteReply
          key={shownSession}
          rootRef={messagesRef}
          sessionId={shownSession}
          viewportRef={viewportRef}
        />
      ) : null}
      {/* No height of its own, and always there: offering the way back never changes how tall
          the conversation is, which would pull a reader near its end back to it. */}
      <div className="agent-follow-dock">
        {away || hasNew ? (
          <button
            aria-label="回到最新消息"
            className="agent-follow"
            data-new={hasNew ? 'true' : undefined}
            onClick={follow}
            title="回到最新消息"
            type="button"
          >
            <AppIcon name="arrow-down" />
          </button>
        ) : null}
      </div>
    </div>
  );
});

interface TurnProps {
  item: AgentTurnView;
  canBranch: boolean;
  onBranchTurn: (turnId: string) => void;
  toolCalls: ReadonlyMap<string, AgentToolActivityEntry>;
  viewportRef: RefObject<HTMLDivElement | null>;
  onLoadTurnOlder: (turnId: string) => () => Promise<boolean | undefined>;
  awaitingContext: boolean;
  idle: boolean;
  earlier: boolean;
  recent: boolean;
  dynamicallyLoadedSteps: ReadonlySet<string>;
  dynamicallyLoadedUsers: ReadonlySet<string>;
  candidate: boolean;
  inbox?: AgentInboxProjection | undefined;
  onChanged: () => void;
  onWatchTurnMemory?: ((turnTaskId: string) => void) | undefined;
  readOnly: boolean;
  hiddenUserMessage?: boolean | undefined;
  hiddenAdditionId?: string | undefined;
  onStopFollowing?: (() => void) | undefined;
}

function pendingAdditionsForTurn(inbox: AgentInboxProjection | undefined, turnTaskId: string) {
  if (!inbox) return [];
  return inbox.messages.filter(
    (message) =>
      message.destination.lane === 'addition' && message.destination.turn_task_id === turnTaskId,
  );
}

function turnPropsEqual(prev: TurnProps, next: TurnProps): boolean {
  if (
    prev.item !== next.item ||
    prev.canBranch !== next.canBranch ||
    prev.onBranchTurn !== next.onBranchTurn ||
    prev.viewportRef !== next.viewportRef ||
    prev.onLoadTurnOlder !== next.onLoadTurnOlder ||
    prev.awaitingContext !== next.awaitingContext ||
    prev.idle !== next.idle ||
    prev.earlier !== next.earlier ||
    prev.recent !== next.recent ||
    prev.dynamicallyLoadedSteps !== next.dynamicallyLoadedSteps ||
    prev.dynamicallyLoadedUsers !== next.dynamicallyLoadedUsers ||
    prev.candidate !== next.candidate ||
    prev.onChanged !== next.onChanged ||
    prev.onWatchTurnMemory !== next.onWatchTurnMemory ||
    prev.readOnly !== next.readOnly ||
    prev.hiddenUserMessage !== next.hiddenUserMessage ||
    prev.hiddenAdditionId !== next.hiddenAdditionId ||
    prev.onStopFollowing !== next.onStopFollowing
  ) {
    return false;
  }
  const turnId = next.item.turn.turn_task_id;
  if (prev.inbox !== next.inbox) {
    const prevAdditions = pendingAdditionsForTurn(prev.inbox, turnId);
    const nextAdditions = pendingAdditionsForTurn(next.inbox, turnId);
    if (prevAdditions.length !== nextAdditions.length) return false;
    if (prevAdditions.length > 0) {
      if (
        prev.inbox?.session_id !== next.inbox?.session_id ||
        prev.inbox?.revision !== next.inbox?.revision
      ) {
        return false;
      }
      for (let i = 0; i < prevAdditions.length; i += 1) {
        if (prevAdditions[i] !== nextAdditions[i]) return false;
      }
    }
  }
  if (prev.toolCalls !== next.toolCalls) {
    for (const message of next.item.assistant_messages) {
      for (const callId of message.tool_call_ids) {
        if (prev.toolCalls.get(callId) !== next.toolCalls.get(callId)) return false;
      }
    }
  }
  return true;
}

const Turn = memo(function TurnInner({
  item,
  canBranch,
  onBranchTurn,
  toolCalls,
  viewportRef,
  onLoadTurnOlder,
  awaitingContext,
  idle,
  earlier,
  recent,
  dynamicallyLoadedSteps,
  dynamicallyLoadedUsers,
  candidate,
  inbox,
  onChanged,
  onWatchTurnMemory,
  readOnly,
  hiddenUserMessage = false,
  hiddenAdditionId,
  onStopFollowing,
}: TurnProps) {
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [footerNoticeHost, setFooterNoticeHost] = useState<HTMLDivElement | null>(null);
  const debug = useUiSettings().settings.show_debug_information;
  const sending = useRef(false);
  const [needsReview, setNeedsReview] = useState(() =>
    uncertainRelated.has(item.turn.turn_task_id),
  );
  const [processShown, setProcessShown] = useTurnChoice<boolean | undefined>(
    `${item.turn.turn_task_id}:shown`,
    undefined,
    {
      sessionId: item.turn.session_id,
      turnTaskId: item.turn.turn_task_id,
      persistToDisk: recent,
      field: { kind: 'processShown' },
    },
  );
  const onLoadThisTurnOlder = useMemo(
    () => onLoadTurnOlder(item.turn.turn_task_id),
    [onLoadTurnOlder, item.turn.turn_task_id],
  );
  const onBranch = useMemo(
    () => (canBranch ? () => onBranchTurn(item.turn.turn_task_id) : undefined),
    [canBranch, onBranchTurn, item.turn.turn_task_id],
  );
  const shouldMountTurnSentinel =
    item.next_messages !== null &&
    item.next_messages !== undefined &&
    (item.next_messages.before_user_event_id != null ||
      !terminalTurn(item.turn.state.state) ||
      processShown === true);
  const uncertain = () => {
    uncertainRelated.add(item.turn.turn_task_id);
    setNeedsReview(true);
  };
  const implementPlan = async () => {
    if (sending.current || needsReview) return;
    sending.current = true;
    setBusy(true);
    try {
      const result = await window.aura.v1.startRelatedAgentTurn({
        session_id: item.turn.session_id,
        source_turn_task_id: item.turn.turn_task_id,
        expected_revision: item.turn.revision,
        kind: 'implement_plan',
        goal_budget: null,
      });
      if (!result.ok) {
        setError(
          failedAction(result.error, '没能开始实施计划', '计划保持原样；请稍后再点“实施”。', {
            conflict: '计划刚刚有了变化，这次没有开始实施；请看最新的计划后再点“实施”。',
          }),
        );
        if (isUnconfirmedCommandOutcome(result.error)) uncertain();
      } else setError(undefined);
      onChanged();
    } catch {
      setError(
        '“实施”的请求没有确认是否送达（与 Aura Core 的连接出了问题），没有自动重发；请先看会话里有没有开始实施的一轮。',
      );
      uncertain();
      onChanged();
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  const rootMessage = item.user_messages.find((m) => m.event_id === item.turn.root_user_event_id);
  const mayContinue = !readOnly && candidate && idle && !inbox?.messages.length;
  // A natural completion answers with its own ModelStep response; the projection
  // names that step, so the text is rendered from one place only — never by
  // comparing report strings, which never matched a model-rewritten answer.
  const finalSource = item.final_text_source;
  const finalStep =
    finalSource?.kind === 'assistant_step'
      ? item.assistant_messages.find(
          (message) => message.model_step_id === finalSource.model_step_id,
        )
      : undefined;
  // What 复制 under the turn copies: the answer, once the turn has one.
  const answer =
    item.turn.state.state !== 'completed' || item.plan
      ? undefined
      : finalStep
        ? {
            source: { kind: 'assistant' as const, model_step_id: finalStep.model_step_id },
            totalBytes: finalStep.text_total_bytes,
          }
        : {
            source: { kind: 'completion' as const, turn_task_id: item.turn.turn_task_id },
            totalBytes:
              item.completion?.total_bytes ??
              new TextEncoder().encode(item.turn.state.final_report).length,
          };
  const changes =
    !readOnly && !item.imported && !mayContinue && terminalTurn(item.turn.state.state) ? (
      <CompletedChanges item={item} onChanged={onChanged} standalone={!answer} />
    ) : null;
  return (
    <section className="agent-turn" data-turn-id={item.turn.turn_task_id}>
      {shouldMountTurnSentinel && item.next_messages ? (
        <HistorySentinel
          cursor={`${item.next_messages.before_user_event_id ?? ''}:${item.next_messages.before_model_step_id ?? ''}`}
          label="此任务的更早消息"
          onLoad={onLoadThisTurnOlder}
          root={viewportRef}
        />
      ) : null}
      {item.auto_continued ? (
        <AutoContinuedNote view={item.auto_continued} />
      ) : item.source?.kind === 'recover' ? (
        <p className="agent-auto-continued" role="note">
          {item.peer_input
            ? `继续处理来自 ${item.peer_input.source_session_title ?? '关联会话'} 的任务`
            : '从上次中断处继续'}
        </p>
      ) : null}
      {item.peer_input && item.source?.kind !== 'recover' ? (
        <article
          aria-label="协作消息"
          className="agent-peer-message"
          data-delivery-id={item.peer_input.delivery_id}
          data-source-session-id={item.peer_input.source_session_id}
        >
          <strong>来自 {item.peer_input.source_session_title ?? '关联会话'}</strong>
          <div className="agent-peer-message-text">{item.peer_input.text}</div>
        </article>
      ) : null}
      {rootMessage ? (
        <UserMessage
          item={item}
          rootMessage={rootMessage}
          flightHidden={hiddenUserMessage}
          recent={recent && !dynamicallyLoadedUsers.has(rootMessage.event_id)}
        />
      ) : null}
      <TurnProcess
        item={item}
        calls={toolCalls}
        awaitingContext={awaitingContext}
        finalStepId={finalSource?.kind === 'assistant_step' ? finalSource.model_step_id : undefined}
        shown={processShown}
        onToggleShown={() => setProcessShown(!processShown)}
        recent={recent}
        dynamicallyLoadedSteps={dynamicallyLoadedSteps}
        dynamicallyLoadedUsers={dynamicallyLoadedUsers}
        onStopFollowing={onStopFollowing}
      />
      {inbox ? (
        <PendingAdditions
          inbox={inbox}
          turnTaskId={item.turn.turn_task_id}
          onChanged={onChanged}
          adoptedIds={new Set(item.user_messages.map((message) => message.event_id))}
          hiddenAdditionId={hiddenAdditionId}
        />
      ) : null}
      {item.plan ? (
        <PlanCard
          plan={item.plan}
          carried={item.imported === true}
          disabled={readOnly || !idle || busy || needsReview}
          onImplement={() => void implementPlan()}
        />
      ) : null}
      {/* A running Goal is shown by its card in 近期活动, not under the answer. */}
      {item.turn.state.state === 'completed' && !item.plan ? (
        finalStep ? (
          // The final answer comes from the answering ModelStep itself, so it is
          // rendered here once through the existing complete-text route.
          <div className="agent-final-report markdown-body">
            <MessageText
              sessionId={item.turn.session_id}
              source={{ kind: 'assistant', model_step_id: finalStep.model_step_id }}
              preview={finalStep.text}
              totalBytes={finalStep.text_total_bytes}
              sealedRevision={finalStep.sealed_revision}
              role="final"
            />
          </div>
        ) : (
          <div className="agent-final-report markdown-body">
            <MessageText
              sessionId={item.turn.session_id}
              source={{ kind: 'completion', turn_task_id: item.turn.turn_task_id }}
              preview={item.completion?.preview ?? item.turn.state.final_report}
              sealedRevision={item.completion?.digest}
              totalBytes={
                item.completion?.total_bytes ??
                new TextEncoder().encode(item.turn.state.final_report).length
              }
              role="final"
            />
          </div>
        )
      ) : null}
      {item.diagnostic || 'reason' in item.turn.state || item.turn.state.state === 'cancelled' ? (
        <p role={item.turn.state.state === 'cancelled' ? 'status' : 'alert'}>
          {turnFailureMessage(
            item.diagnostic ??
              ('reason' in item.turn.state ? item.turn.state.reason : 'agent.cancelled'),
            mayContinue,
          )}
          {(() => {
            const identity = debug ? agentDiagnosticIdentity(item.diagnostic) : undefined;
            return identity ? (
              <small className="agent-diagnostic-identity">{identity}</small>
            ) : null;
          })()}
        </p>
      ) : null}
      <HookTurnSummary item={item} />
      {item.source?.kind === 'implement_plan' ? <small>按上面的计划实施</small> : null}
      {needsReview ? (
        <p role="status">
          上次“实施”的结果没有确认，没有自动重发；请先看会话里有没有开始实施的一轮，确认没有再点下面的按钮。
          <button
            type="button"
            onClick={() => {
              uncertainRelated.delete(item.turn.turn_task_id);
              setNeedsReview(false);
              setError(undefined);
            }}
          >
            已核对，允许再次操作
          </button>
        </p>
      ) : null}
      {error ? <p role="alert">{error}</p> : null}
      {answer || terminalTurn(item.turn.state.state) ? (
        // The answer's actions sit
        // just under the line that ends the turn; what the turn took sits at its right.
        <footer className="agent-turn-footer">
          <div className="agent-turn-footer-row">
            {mayContinue ? (
              <ContinueButton
                key={item.turn.revision}
                item={item}
                onChanged={onChanged}
                earlier={earlier}
                noticeHost={footerNoticeHost}
              />
            ) : null}
            {answer ? (
              <ReplyActions
                sessionId={item.turn.session_id}
                {...answer}
                onBranch={onBranch}
                noticeHost={footerNoticeHost}
              >
                {changes}
              </ReplyActions>
            ) : (
              changes
            )}
            <TurnMemorySummary
              memoryOrganization={item.memory_organization}
              onRetry={
                !readOnly && item.imported !== true && item.turn.state.state === 'completed'
                  ? async () => {
                      const result = await window.aura.v1.memory.invoke(
                        'memory.maintenance.retry',
                        {
                          session_id: item.turn.session_id,
                          turn_task_id: item.turn.turn_task_id,
                        },
                      );
                      if (!result.ok) {
                        return {
                          completed: false,
                          message: userMessage(result.error, '未能重新开始记忆整理，请稍后再试。'),
                        };
                      }
                      if (result.value.completed) {
                        onWatchTurnMemory?.(item.turn.turn_task_id);
                      }
                      onChanged();
                      return {
                        completed: result.value.completed,
                        message: result.value.message,
                      };
                    }
                  : undefined
              }
            />
            {terminalTurn(item.turn.state.state) ? <TurnSummary item={item} /> : null}
          </div>
          <div className="agent-turn-footer-notices" ref={setFooterNoticeHost} />
        </footer>
      ) : null}
    </section>
  );
}, turnPropsEqual);
