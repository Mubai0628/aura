import { userMessage } from './user-message';

const FAILURE_SETTLEMENT_PENDING = 'agent.failure_settlement_pending';
const DISABLED_MODEL = '这个会话用的模型已停用。请先重新启用它或选择其他模型。';

export function isFailureSettlementPending(diagnostic?: string | null): boolean {
  return diagnostic === FAILURE_SETTLEMENT_PENDING;
}

/**
 * Why a turn ended, for Aura's own reasons, in sentences about the task. They speak of the task,
 * so they are read for a turn only, never for a command refused with the same code.
 */
const turnMessages: Record<string, string> = {
  'agent.cancelled': '这一轮已停止，已完成的操作记录仍可查看。',
  'agent.core_restarted': 'Aura Core 重启时这一轮中断了。可以展开过程查看已完成的步骤。',
  'agent.transport_interrupted': '连接中断，部分操作的结果可能还没有确认。请先核对过程记录。',
  'agent.mode_paused': '任务模式已暂停。可以在近期活动里查看进度和处理方式。',
  'agent.mode_terminated': '这个任务模式已结束，之前的执行记录仍可查看。',
  'agent.goal_budget_exhausted': 'Goal 的预算已用完。请先在近期活动里调整预算。',
  'agent.model_binding_required': '这个会话尚未选择模型，这一步没有发出。请先选择模型。',
  'model.profile_disabled': DISABLED_MODEL,
  [FAILURE_SETTLEMENT_PENDING]:
    'Aura 暂时无法确认停止状态是否已保存。请重新打开会话核对状态，或点击“停止当前任务”。',
  'agent.tool_outcome_unknown':
    '工具请求已经发出，执行结果待确认。请先核对相关文件或进程，避免重复操作。',
  'agent.run_panicked':
    '这一步执行时 Aura 内部出错，任务已暂停。过程输出仍可阅读，详情已记入 Core 日志。',
  'model.profile_missing':
    '这个会话用的模型已不存在或已停用，这一步没有发出。请在输入框上方选择其他模型。',
  'model.endpoint_snapshot_mismatch':
    '准备这一步时，模型的连接或密钥有变。任务已暂停，继续时会使用新设置。',
  'model.credential_changed':
    '准备这一步时，模型的连接或密钥有变。任务已暂停，继续时会使用新设置。',
  'model.event_channel_closed': '与模型服务的内部通道意外关闭，这一步没有完成。',
  'agent.store_refused': 'Aura 的数据库正忙，这一步没有开始。请稍后再试。',
  'agent.store_unknown': 'Aura 的数据库没有及时答复，写入结果待确认。请先刷新并核对执行记录。',
  'agent.store_failed': 'Aura 的数据库读写失败。请重启 Aura 后核对任务进度。',
  'agent.store_unavailable': 'Aura 的数据库暂时不可用。请重启 Aura 后核对任务进度。',
  'context.compaction_no_progress':
    '压缩较早的对话后，剩余空间仍然不足。请清理较早的工具结果，或换一个上下文更大的模型。',
  'context.budget_overflow':
    '压缩较早的对话后，剩余空间仍然不足。请清理较早的工具结果，或换一个上下文更大的模型。',
  'agent.output_limit_exhausted':
    '模型连续多次在思考或生成阶段触及最大输出上限，未能产生有效回复或工具调用，任务已暂停。可调大模型的最大输出上限、适当降低思考档位，或手动压缩上下文后继续。',
};

export const TURN_FALLBACK =
  '这一步没有完成，任务已暂停。可以展开过程查看记录，或在输入框说明下一步。';

export function turnFailureMessage(text: string, canContinue = false): string {
  // Filenames quoted by Core can contain strings that look like failure codes.
  const diagnostics = text.replace(/「[^」]*」/gu, '');
  const known = diagnostics.startsWith('model profile is disabled:')
    ? DISABLED_MODEL
    : !diagnostics.includes('agent.provider_failed')
      ? Object.entries(turnMessages).find(([code]) => diagnostics.includes(code))?.[1]
      : undefined;
  const reason = known ?? userMessage(text, TURN_FALLBACK);
  if (!canContinue || diagnostics.includes(FAILURE_SETTLEMENT_PENDING)) return reason;
  return reason + '点“继续”可从中断处接着做。';
}
