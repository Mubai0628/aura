import type { AgentChangeEntry, AgentTurnView } from '@aura/contracts/generated';
import { localTime } from '../../../shared/local-time';

export const canRestoreFile = (entry: AgentChangeEntry) =>
  entry.can_restore && !entry.can_reapply && entry.kind !== 'restored' && entry.kind !== 'conflict';

/** "21:17" today, "10月27日 21:17" on another day; 24-hour local time. */
export function restartTime(at: string, now = new Date()): string {
  return localTime(at, now);
}

/** Whether `item` is an interrupted turn with a recoverable input. */
export function continuable(item: AgentTurnView, last: boolean, idle: boolean): boolean {
  if (!last || !idle || item.imported) return false;
  const { state, root_user_event_id } = item.turn;
  // A peer delivery never turns into ordinary user input. An old, unbound delivery or a
  // withdrawn assignment cannot safely be started by the recipient.
  if (
    item.peer_input &&
    (item.peer_input.delivery_id !== root_user_event_id ||
      (state.state === 'cancelled' && !item.peer_input.recipient_stopped))
  )
    return false;
  if (!root_user_event_id)
    return state.state === 'recovery_required' && state.reason === 'agent.core_restarted';
  const reason = 'reason' in state ? state.reason : undefined;
  for (const code of [
    'agent.mode_paused',
    'agent.mode_terminated',
    'agent.failure_settlement_pending',
  ]) {
    if (reason === code || item.diagnostic === code) return false;
  }
  return (
    state.state === 'cancelled' || state.state === 'failed' || state.state === 'recovery_required'
  );
}

/** Each original input has at most one eligible head. Any later attempt, even a
 * successful one, permanently supersedes the previous button. */
export function continuationHeads(turns: readonly AgentTurnView[]) {
  const seen = new Set<string>();
  const heads = new Set<string>();
  for (let i = turns.length - 1; i >= 0; i--) {
    const item = turns[i]!;
    const root = item.turn.root_user_event_id;
    if (root && seen.has(root)) continue;
    if (root) seen.add(root);
    if (i !== turns.length - 1 && (!root || item.turn.mode !== 'normal')) continue;
    if (continuable(item, true, true)) heads.add(item.turn.turn_task_id);
  }
  return heads;
}
