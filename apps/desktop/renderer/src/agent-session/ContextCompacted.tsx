import type {
  AgentContextClearedView,
  AgentContextCompactedView,
  AgentContextCompactionFailedView,
} from '@aura/contracts/generated';
import type { ReactNode } from 'react';

const tokens = (value: number) =>
  new Intl.NumberFormat('zh-CN', { notation: 'compact', maximumFractionDigits: 1 }).format(value);

/** How large the request was counted before and after, when it is known. */
const sizes = (before?: number | null, after?: number | null) =>
  before != null && after != null ? `（约 ${tokens(before)} → ${tokens(after)} tokens）` : '';

function ContextNote({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div aria-label={label} className="agent-context-compacted" role="note">
      <span aria-hidden="true" className="agent-context-compacted-line" />
      <span className="agent-context-compacted-text">{children}</span>
      <span aria-hidden="true" className="agent-context-compacted-line" />
    </div>
  );
}

/**
 * Where the
 * context was compacted, the turn says so — older history became a summary and the recent part
 * stayed as it was — so a meter that fell has its reason in the conversation.
 */
export function ContextCompacted({ compacted }: { compacted: AgentContextCompactedView }) {
  const cleared = compacted.cleared_tool_results ?? 0;
  return (
    <ContextNote label="上下文已压缩">
      {compacted.manual ? '已按你的要求压缩上下文' : '上下文接近上限，已自动压缩'}
      {sizes(compacted.input_tokens_before, compacted.input_tokens_after)}：
      {cleared > 0 ? `${cleared} 项工具结果改为按需读取，` : ''}较早的内容换成了摘要
      {compacted.retained_recent_tokens > 0
        ? `，最近约 ${tokens(compacted.retained_recent_tokens)} tokens 原样保留`
        : ''}
      。
    </ContextNote>
  );
}

/** The request kept references to tool bodies that can still be read in this session. */
export function ContextCleared({ cleared }: { cleared: AgentContextClearedView }) {
  return (
    <ContextNote label="工具结果按需读取">
      {cleared.cleared_tool_results} 项工具结果改为按需读取
      {sizes(cleared.input_tokens_before, cleared.input_tokens_after)}。
    </ContextNote>
  );
}

function compactionFailureReason(code: string): string {
  if (code.startsWith('context.compaction.model_output_invalid')) return '摘要输出未通过校验';
  if (code === 'context.compaction_window_insufficient') return '窗口余量不足';
  if (code.includes('timeout')) return '请求超时';
  if (code.startsWith('transport.')) return '模型连接异常';
  return '未生成有效摘要';
}

/** A non-blocking notice when automatic compaction fell short and execution continued. */
export function ContextCompactionFailed({ failed }: { failed: AgentContextCompactionFailedView }) {
  return (
    <ContextNote label="自动压缩未完成">
      本次自动压缩未完成（{compactionFailureReason(failed.code)}），已保留当前上下文继续执行。
    </ContextNote>
  );
}

/**
 * The step went through the
 * provider's backup connection, because the one before it failed before answering.
 */
export function BackupConnectionNote({ name }: { name: string }) {
  return <ContextNote label="已改用备用连接">已改用备用连接「{name}」</ContextNote>;
}
