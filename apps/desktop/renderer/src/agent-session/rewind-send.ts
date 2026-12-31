import type { AgentUserMessageView } from '@aura/contracts/generated';
import { isUnconfirmedCommandOutcome } from '../../../shared/ipc-request-failure';
import { submissionsPaused } from '../installer/participants';
import { readSessionModelSelector } from '../model-projection-store';
import { sessionReasoning } from '../reasoning-effort';
import { sessionSpeed } from '../speed-mode';
import { branchFrom, type BranchMade } from './branch';
import { answerMissing, failedAction } from './failure-text';
import { rewindContent } from './rewind-content';

export type EditTarget = { session: string; turn: string; message: AgentUserMessageView };
type Failure = { error: string; review?: boolean; branch?: BranchMade };
type Outcome = Failure | { sent: BranchMade } | { restoreStopped: true };

// One editor owns at most one branch. A definitive submission refusal can be
// retried in it. An unknown outcome must be checked before doing anything else.
export function editSubmission() {
  let branch: BranchMade | undefined;
  let model: string | undefined;
  return async (
    target: EditTarget,
    text: string,
    parts: Parameters<typeof rewindContent>[1],
    restore?: () => Promise<boolean>,
  ): Promise<Outcome> => {
    if (submissionsPaused()) return { error: '正在准备退出，取消退出后可再发送。' };
    let extra: Awaited<ReturnType<typeof rewindContent>>;
    try {
      extra = await rewindContent(target.session, parts);
    } catch {
      return { error: '无法读取原附件。请检查附件，或移除后再发送。' };
    }
    if (!branch) {
      try {
        model =
          (await readSessionModelSelector(target.session)).payload.selected_model_profile_id ??
          undefined;
      } catch {
        return { error: '暂时无法确认模型，请检查连接后重试。' };
      }
      if (!model) return { error: '请先为当前会话选择模型。' };
      if (submissionsPaused()) return { error: '正在准备退出，消息未发送。' };
      // Validate attachments and model before changing files. A missing or partial
      // receipt must not create a branch, submit an input or retry the write.
      if (restore && !(await restore())) return { restoreStopped: true };
      if (submissionsPaused()) return { error: '正在准备退出，消息未发送。' };
      try {
        branch = await branchFrom(target.session, target.turn, {
          eventId: target.message.event_id,
          model,
        });
      } catch (error) {
        const message =
          error && typeof error === 'object' && 'message' in error ? String(error.message) : '';
        if (
          answerMissing(error) ||
          message.includes('agent.branch_unknown') ||
          error instanceof Error
        ) {
          return {
            error: '分支创建结果未确认。请先在侧边栏核对，消息没有自动重发。',
            review: true,
          };
        }
        return { error: failedAction(error, '未能创建分支', '原会话已保留，请刷新后再试。') };
      }
    }
    if (branch.modelNotKept || !model)
      return { error: '分支未能沿用原模型，消息尚未发送。请检查模型设置。', review: true, branch };
    if (submissionsPaused()) return { error: '正在准备退出，消息未发送。', branch };
    const id = branch.session_id;
    const effort = sessionReasoning(id, model);
    const speed = sessionSpeed(id, model);
    const unknown: Failure = { error: '发送结果未确认，请打开分支核对。', branch, review: true };
    try {
      const sent = await window.aura.v1.submitAgentMessage({
        session_id: id,
        text,
        destination: { lane: 'next_turn' },
        ...extra,
        ...(effort && { reasoning_effort: effort }),
        ...(speed && { speed_mode: speed }),
      });
      if (sent.ok) return { sent: branch };
      if (isUnconfirmedCommandOutcome(sent.error) || answerMissing(sent.error)) return unknown;
      return {
        error: failedAction(sent.error, '消息未发送', '你的修改仍在这里，重试将沿用刚才的分支。'),
        branch,
      };
    } catch {
      return unknown;
    }
  };
}
