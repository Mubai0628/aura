import type { QueryAnswer, UserQuery } from '@aura/contracts/generated';
import { useCallback, useId, useMemo, useRef, useState } from 'react';
import { AppIcon } from '../../app-icons';
import { leaveDock } from '../dock-card';
import { connectionCause, failedAction } from '../failure-text';
import { useHumanWait } from '../human-wait';
import { useUncovered } from '../uncovered';
import { WaitCountdown } from '../WaitCountdown';
import { draftAnswer, type QuestionDraft } from './query-draft';
import { QueryPager } from './QueryPager';
import { QueryQuestionBlock } from './QueryQuestion';
import '../dock-card.css';
import './query.css';

/** Core's refusals that mean the question is no longer waiting for this answer. */
const ENDED = ['agent.query_missing', 'agent.query_changed'];

const EMPTY: QuestionDraft = { custom: false, customText: '' };

/**
 * The model's question to the user. Every question takes the user's own
 * words; the user may decline; left alone for 30 s a countdown shows, and when it runs out the
 * question ends as "no response" so the rest of the task is not held up. The model is told which,
 * and never decides for the user. Several questions show one at a time, the user moving between
 * them; the answers go once every one is answered.
 */
export function QueryForm({
  query,
  sessionId,
  deadlineAt,
  onChanged,
}: {
  query: UserQuery;
  sessionId: string;
  /** When Core ends the question as "no response" unless it is touched. */
  deadlineAt?: string | null | undefined;
  onChanged: () => void;
}) {
  const target = useMemo(
    () => ({
      kind: 'query' as const,
      agent_run_id: query.agent_run_id,
      query_id: query.query_id,
    }),
    [query.agent_run_id, query.query_id],
  );
  const {
    mount,
    focus,
    blur,
    touch,
    deadlineAt: waitDeadline,
    held,
    focusedUntil,
  } = useHumanWait<HTMLFormElement>(sessionId, target);
  const questions = query.input.questions;
  const [drafts, setDrafts] = useState<Record<string, QuestionDraft>>(() =>
    Object.fromEntries(
      questions.map((question) => [
        question.id,
        {
          custom: false,
          customText: '',
          value:
            question.answer_type.type === 'multi_choice'
              ? { answer: 'choices' as const, ids: [] }
              : undefined,
        },
      ]),
    ),
  );
  const [shown, setShown] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const answered = questions.map(
    (question) => typeof draftAnswer(question, drafts[question.id] ?? EMPTY) !== 'string',
  );
  const at = Math.min(shown, questions.length - 1);
  const current = questions[at];
  const titleId = useId();
  const card = useRef<HTMLFormElement | null>(null);
  const place = useCallback(
    (node: HTMLFormElement | null) => {
      card.current = node;
      mount(node);
    },
    [mount],
  );
  const measure = useUncovered(card, `${at} ${current ? drafts[current.id]?.custom === true : ''}`);
  const show = (index: number) => {
    measure();
    setError(undefined);
    setShown(index);
  };
  const send = async (answers: QueryAnswer[]) => {
    setBusy(true);
    try {
      const result = await window.aura.v1.answerAgentQuery({
        session_id: sessionId,
        agent_run_id: query.agent_run_id,
        query_id: query.query_id,
        expected_revision: query.revision,
        answers,
      });
      if (!result.ok) {
        setError(
          ENDED.some((code) => `${result.error.code ?? ''} ${result.error.message}`.includes(code))
            ? '这个问题已经结束（超时、任务已停止或问题已更新），你的回答没有送达；请看最新的问题，或在输入框说明。'
            : failedAction(result.error, '回答没有送达', '问题仍在等你回答；请再提交一次。'),
        );
        return;
      }
      setError(undefined);
      await leaveDock(card.current);
      onChanged();
    } catch (reason) {
      const cause = connectionCause(reason) ?? '与 Aura Core 的连接出了问题';
      setError(`回答是否送达没有确认（${cause}），没有自动重发；请看问题是否还在等你回答。`);
      onChanged();
    } finally {
      setBusy(false);
    }
  };
  const submit = () => {
    const answers: QueryAnswer[] = [];
    for (const [index, question] of questions.entries()) {
      const value = draftAnswer(question, drafts[question.id] ?? EMPTY);
      if (typeof value === 'string') {
        setShown(index);
        setError(questions.length > 1 ? `第 ${index + 1} 题：${value}` : value);
        return;
      }
      answers.push({ question_id: question.id, value });
    }
    void send(answers);
  };
  const decline = () =>
    void send(
      questions.map((question) => ({ question_id: question.id, value: { answer: 'declined' } })),
    );
  return (
    <form
      aria-label="回答当前问题"
      className="dock-card agent-query"
      ref={place}
      onFocusCapture={focus}
      onBlurCapture={blur}
      onKeyDownCapture={touch}
      onPointerDownCapture={touch}
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <header>
        <AppIcon name="chat" />
        <strong className="agent-query-text" id={titleId}>
          {current?.text}
        </strong>
        <WaitCountdown
          deadlineAt={waitDeadline ?? deadlineAt}
          held={held}
          focusedUntil={focusedUntil}
        />
        {questions.length > 1 ? (
          <QueryPager
            answered={answered}
            count={questions.length}
            current={at}
            disabled={busy}
            onShow={show}
          />
        ) : null}
      </header>
      {current ? (
        <QueryQuestionBlock
          disabled={busy}
          draft={drafts[current.id] ?? EMPTY}
          key={current.id}
          onDraft={(draft) => {
            if (draft.custom !== (drafts[current.id]?.custom === true)) measure();
            setError(undefined);
            setDrafts((old) => ({ ...old, [current.id]: draft }));
          }}
          query={query}
          question={current}
          sessionId={sessionId}
          titleId={titleId}
        />
      ) : null}
      {error ? (
        <p className="dock-card-error" role="alert">
          {error}
        </p>
      ) : null}
      <footer className="dock-card-answers">
        <button
          aria-busy={busy || undefined}
          className="button is-primary is-small"
          disabled={busy || answered.includes(false)}
          type="submit"
        >
          提交回答
        </button>
        <button className="button is-small" disabled={busy} onClick={decline} type="button">
          拒绝回答
        </button>
      </footer>
    </form>
  );
}
