import type { AgentTurnView } from '@aura/contracts/generated';
import { GOAL_WORDS, goalPhase } from '../goal/goal-state';
import { EndedAgo } from './EndedAgo';
import { turnDuration } from './turn-duration';

const amount = (value: number) => value.toLocaleString('zh-CN');

/**
 * What a finished turn took, at the right of the line under its answer: its Goal's outcome and
 * usage, how long ago it ended, then its time.
 */
export function TurnSummary({ item }: { item: AgentTurnView }) {
  const duration = turnDuration(item);
  const goal = item.goal;
  if (!duration && !goal) return null;
  const phase = goal ? goalPhase(goal, false, false) : undefined;
  return (
    <p className="agent-turn-summary">
      {goal && phase ? (
        <span className="agent-turn-goal" role="status">
          <span className={`agent-turn-goal-chip is-${phase}`}>Goal {GOAL_WORDS[phase]}</span>
          <span className="agent-turn-goal-chip">
            Token{' '}
            <span className="agent-turn-goal-value">
              {amount(goal.consumed_tokens)} /{' '}
              {goal.budget.max_tokens == null ? '未设预算' : amount(goal.budget.max_tokens)}
            </span>
          </span>
          <span className="agent-turn-goal-chip">
            模型步数{' '}
            <span className="agent-turn-goal-value">
              {goal.consumed_turns} / {goal.budget.max_turns ?? '未设预算'}
            </span>
          </span>
          {goal.latest_check_model_step ? (
            <span className="agent-turn-goal-chip">已检查进度</span>
          ) : null}
        </span>
      ) : null}
      {duration && Number.isFinite(Date.parse(item.turn.updated_at)) ? (
        <EndedAgo endedAt={Date.parse(item.turn.updated_at)} />
      ) : null}
      {duration ? (
        <span className="agent-elapsed" aria-label={`耗时 ${duration}`}>
          {duration}
        </span>
      ) : null}
    </p>
  );
}
