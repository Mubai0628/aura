import type {
  AgentAttachmentDraft,
  AgentMessageReference,
  AgentTaskMode,
  GoalBudget,
} from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import {
  type IpcFailureLike,
  isUnconfirmedCommandOutcome,
} from '../../../shared/ipc-request-failure';
import { copySessionReasoning, sessionReasoning } from '../reasoning-effort';
import { copySessionSpeed, sessionSpeed } from '../speed-mode';
import { getComposerDraft, updateComposerDraft } from './composer-drafts';
import { quotesOf, removeQuotes } from './quote-reply/quote-store';
import { quotedMessage } from './quote-reply/quote-text';
import { acceptSending, endSending, startSending } from './sending';
import { userMessage } from './user-message';
import { failedAction } from './failure-text';
import { NotSent } from './first-send-failure';

/**
 * What a message that did not go out says: one that may have gone out says so, and a full queue or
 * a queue that just changed says what to do instead of blaming the model or the connection.
 */
export function sendFailure(error: IpcFailureLike & { message: string }): string {
  if (isUnconfirmedCommandOutcome(error))
    return '没有等到 Aura Core 的答复，这条消息可能已经发出；草稿已保留。请先看消息历史和队列，确认没有发出再发送。';
  if (error.message.includes('agent.inbox_full'))
    return '排队的消息太多，这条没有加入；草稿已保留，请等队列处理掉一些后再发。';
  if (error.message.includes('revision or identity conflict'))
    return '队列刚刚有了变化，这条消息没有发出；草稿已保留，请再点发送。';
  return userMessage(error, '消息未发送，请检查模型与连接后重试。');
}

/** What a /init or /compact that did not start says, by the same causes as a failed send. */
export function taskStartFailure(
  error: IpcFailureLike & { message: string },
  task: '初始化' | '压缩',
): string {
  if (isUnconfirmedCommandOutcome(error))
    return `没有等到 Aura Core 的答复，${task}可能已经开始；草稿已保留。请先看消息历史，确认没有开始再试。`;
  return failedAction(error, `${task}没有开始`, '草稿已保留；请检查模型和连接后再试。');
}

export interface SubmissionPreparation {
  prepare: (modelId: string) => Promise<string>;
  /** The message stays shown as being sent until this resolves. */
  accepted: (sessionId: string, text: string) => void | Promise<void>;
}
/** How long a message sent before the model list arrived waits for it. */
const MODEL_WAIT_MS = 5_000;
const MODEL_POLL_MS = 50;

/**
 * `modelPending`: the model is not known yet because the list it comes from is still being read
 * (a new conversation's default). A message sent meanwhile waits for it instead of being refused.
 */
export function useComposerSubmission(
  sessionId: string,
  activeTurn: string | undefined,
  modelId: string | undefined,
  queuePending: boolean,
  onChanged: () => void,
  preparation?: SubmissionPreparation,
  modelPending = false,
) {
  const latestModel = useRef(modelId);
  const latestPending = useRef(modelPending);
  useEffect(() => {
    latestModel.current = modelId;
    latestPending.current = modelPending;
  });
  /** The model to start with: one still being read is waited for, for a few seconds. */
  const settledModel = async (): Promise<string | undefined> => {
    for (
      let waited = 0;
      !latestModel.current && latestPending.current && waited < MODEL_WAIT_MS;
      waited += MODEL_POLL_MS
    )
      await new Promise((resolve) => setTimeout(resolve, MODEL_POLL_MS));
    return latestModel.current;
  };
  const [savedDraft, updateDraft] = useState(() => getComposerDraft(sessionId)?.text ?? '');
  const [mode, setMode] = useState<AgentTaskMode>('normal');
  const [budgetTokens, setBudgetTokens] = useState('');
  const [budgetTurns, setBudgetTurns] = useState('');
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const [error, setError] = useState<string>();
  const [needsReview, updateNeedsReview] = useState(
    () => getComposerDraft(sessionId)?.needsReview ?? false,
  );
  const setNeedsReview = (value: boolean) => {
    updateComposerDraft(sessionId, {
      text: getComposerDraft(sessionId)?.text ?? savedDraft,
      needsReview: value,
    });
    updateNeedsReview(value);
  };
  const setDraft = (text: string) => {
    if (!updateComposerDraft(sessionId, { text, needsReview }))
      setError('草稿暂时无法保存到本机，请保留内容后再离开。');
    updateDraft(text);
  };
  /**
   * Sends the draft; `skillIds` are the Skills chosen for the turn it starts, `attachments` the
   * pictures and files added to it, `references` what it refers to besides the paths in its
   * words. While a task runs the message waits in the queue for the next turn. Resolves
   * true when the message was accepted, so the composer can clear its choices.
   */
  const send = async (
    skillIds: readonly string[] = [],
    attachments: readonly AgentAttachmentDraft[] = [],
    references: readonly AgentMessageReference[] = [],
    continueTurn = false,
    draft = savedDraft,
  ): Promise<boolean> => {
    // Passages replied to with 回复 go before the typed words, as Markdown quotes.
    const quotes = quotesOf(sessionId);
    if (
      continueTurn &&
      (draft.trim() || quotes.length || activeTurn || queuePending || mode !== 'normal')
    )
      return false;
    const message = continueTurn ? '继续' : quotedMessage(quotes, draft);
    if (
      sending.current ||
      needsReview ||
      (!message.trim() && !attachments.length && !references.length)
    )
      return false;
    const skills = skillIds.length ? { skill_ids: [...skillIds] } : {};
    const attached = attachments.length ? { attachments: [...attachments] } : {};
    const referred = references.length ? { references: [...references] } : {};
    sending.current = true;
    setBusy(true);
    setError(undefined);
    let requestStarted = false;
    // A message that starts a turn shows at once where the conversation will show it, and the
    // composer empties; if it is not accepted the text comes back. The saved draft keeps it
    // until it is accepted, and the quotes stay in their blocks.
    let shown: { text: string; files: string[] } | undefined;
    const showing = new Set<string>();
    const show = (key: string) => {
      if (!shown || showing.has(key)) return;
      startSending(key, shown);
      showing.add(key);
    };
    const unshow = () => {
      showing.forEach(endSending);
      if (!shown) return;
      const typed = getComposerDraft(sessionId)?.text;
      if (!continueTurn) setDraft(typed && typed !== draft ? `${draft}\n${typed}` : draft);
    };
    try {
      const special = !activeTurn && !queuePending && mode !== 'normal';
      const budget: GoalBudget = {
        max_tokens: budgetTokens ? Number(budgetTokens) : null,
        max_turns: budgetTurns ? Number(budgetTurns) : null,
      };
      const model = activeTurn || queuePending || modelId ? modelId : await settledModel();
      if (!activeTurn && !queuePending && !model) {
        setError('请先选择已配置的模型。');
        return false;
      }
      if (mode !== 'normal' && (Boolean(activeTurn) || queuePending)) {
        setError('切换 Plan 或 Goal 只能在空闲时开始。这条消息不会进入队列或追加。');
        return false;
      }
      if (
        special &&
        mode === 'goal' &&
        [budget.max_tokens, budget.max_turns].some(
          (n) => n != null && (!Number.isSafeInteger(n) || n <= 0),
        )
      ) {
        setError('Goal 预算需填写正整数，留空表示不设置该项。');
        return false;
      }
      if (!activeTurn && !queuePending) {
        shown = { text: message, files: attachments.map(attachmentName) };
        show(sessionId);
        updateDraft('');
      }
      const targetSession = preparation && model ? await preparation.prepare(model) : sessionId;
      show(targetSession);
      // The conversation's own thinking level for its model goes with the message; a new
      // conversation takes the one its draft chose.
      copySessionReasoning(sessionId, targetSession);
      const level = model ? sessionReasoning(targetSession, model) : undefined;
      const reasoning = level ? { reasoning_effort: level } : {};
      // So does its speed mode; Core sends it only when the model's settings allow speed modes.
      copySessionSpeed(sessionId, targetSession);
      const speed = model ? sessionSpeed(targetSession, model) : undefined;
      const speedMode = speed ? { speed_mode: speed } : {};
      requestStarted = true;
      const result =
        special && model
          ? await window.aura.v1.startAgent({
              session_id: targetSession,
              model_profile_id: model,
              text: message,
              mode,
              goal_budget: mode === 'goal' ? budget : null,
              ...skills,
              ...reasoning,
              ...speedMode,
              ...attached,
              ...referred,
            })
          : await window.aura.v1.submitAgentMessage({
              session_id: targetSession,
              text: message,
              destination: { lane: 'next_turn' },
              ...skills,
              ...reasoning,
              ...speedMode,
              ...attached,
              ...referred,
            });
      if (!result.ok) {
        unshow();
        setError(sendFailure(result.error));
        if (isUnconfirmedCommandOutcome(result.error)) setNeedsReview(true);
        onChanged();
        return false;
      }
      const firstName =
        attachments[0]?.kind === 'file' ? attachments[0].path : attachments[0]?.name;
      await preparation?.accepted(targetSession, draft.trim() ? draft : (firstName ?? message));
      setDraft('');
      removeQuotes(
        sessionId,
        quotes.map((quote) => quote.id),
      );
      setMode('normal');
      showing.forEach((key) => (key === targetSession ? acceptSending(key) : endSending(key)));
      onChanged();
      return true;
    } catch (reason) {
      unshow();
      setError(userMessage(reason, '发送结果未确认。草稿已保留，请核对消息历史与队列。'));
      if (
        !(reason instanceof NotSent) &&
        (requestStarted || !preparation || !getComposerDraft(sessionId)?.serverSessionId)
      )
        setNeedsReview(true);
      onChanged();
      return false;
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  /** `/init`: start the initialization task; the draft is the user's optional note. */
  const sendInit = async (draft = savedDraft): Promise<boolean> => {
    if (sending.current || needsReview) return false;
    if (activeTurn || queuePending) {
      setError('当前任务结束、排队消息处理完之后才能初始化。');
      return false;
    }
    sending.current = true;
    setBusy(true);
    setError(undefined);
    let requestStarted = false;
    try {
      const model = modelId ?? (await settledModel());
      if (!model) {
        setError('请先选择已配置的模型。');
        return false;
      }
      const targetSession = preparation ? await preparation.prepare(model) : sessionId;
      requestStarted = true;
      const result = await window.aura.v1.startWorkspaceInit({
        session_id: targetSession,
        model_profile_id: model,
        text: draft,
      });
      if (!result.ok) {
        setError(taskStartFailure(result.error, '初始化'));
        if (isUnconfirmedCommandOutcome(result.error)) setNeedsReview(true);
        onChanged();
        return false;
      }
      await preparation?.accepted(targetSession, '初始化工作区');
      setDraft('');
      onChanged();
      return true;
    } catch (reason) {
      setError(
        userMessage(
          reason,
          '没有等到 Aura Core 的答复，初始化可能已经开始；草稿已保留。请先看消息历史，确认没有开始再试。',
        ),
      );
      if (
        !(reason instanceof NotSent) &&
        (requestStarted || !preparation || !getComposerDraft(sessionId)?.serverSessionId)
      )
        setNeedsReview(true);
      onChanged();
      return false;
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  /**
   * `/compact` while nothing runs: a one-off task that compacts the conversation first; the
   * draft is what the summary should keep.
   */
  const sendCompaction = async (draft = savedDraft): Promise<boolean> => {
    if (sending.current || needsReview) return false;
    if (activeTurn || queuePending) {
      setError('当前任务结束、排队消息处理完之后才能开始压缩。');
      return false;
    }
    if (!modelId) {
      setError('请先选择已配置的模型。');
      return false;
    }
    sending.current = true;
    setBusy(true);
    setError(undefined);
    try {
      const result = await window.aura.v1.startAgentCompaction({
        session_id: sessionId,
        model_profile_id: modelId,
        focus: draft.trim() || null,
      });
      if (!result.ok) {
        setError(taskStartFailure(result.error, '压缩'));
        if (isUnconfirmedCommandOutcome(result.error)) setNeedsReview(true);
        onChanged();
        return false;
      }
      setDraft('');
      onChanged();
      return true;
    } catch (reason) {
      setError(
        userMessage(
          reason,
          '没有等到 Aura Core 的答复，压缩可能已经开始；草稿已保留。请先看消息历史，确认没有开始再试。',
        ),
      );
      setNeedsReview(true);
      onChanged();
      return false;
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };
  return {
    draft: savedDraft,
    setDraft,
    mode,
    setMode,
    budgetTokens,
    setBudgetTokens,
    budgetTurns,
    setBudgetTurns,
    busy,
    error,
    needsReview,
    acknowledge: () => {
      setNeedsReview(false);
      setError(undefined);
    },
    send,
    continueTurn: () => send([], [], [], true),
    sendInit,
    sendCompaction,
  };
}

/** The name a picture or file is shown by while it is sent. */
function attachmentName(attachment: AgentAttachmentDraft): string {
  return attachment.kind === 'file'
    ? (attachment.path.split(/[\\/]/u).at(-1) ?? attachment.path)
    : attachment.name;
}
