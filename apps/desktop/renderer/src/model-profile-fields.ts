/** The model profile fields whose value can keep 保存 from being pressed. */
export type ProfileField =
  | 'provider_model_name'
  | 'display_name'
  | 'context_window'
  | 'max_output_tokens'
  | 'historical_tokens'
  | 'compaction_threshold_percent';

export const DEFAULT_COMPACTION_THRESHOLD_PERCENT = 85;
export const MIN_COMPACTION_THRESHOLD_PERCENT = 25;
export const MAX_COMPACTION_THRESHOLD_PERCENT = 95;
export const MAX_OUTPUT_WINDOW_PERCENT = 80;

export function maxOutputTokensForWindow(windowTokens: number): number {
  return Math.max(1, Math.floor((windowTokens * MAX_OUTPUT_WINDOW_PERCENT) / 100));
}

export interface ProfileFieldValues {
  providerModelName: string;
  displayName: string;
  contextWindow: number | '';
  effectiveWindow?: number | undefined;
  maxOutputTokens: number | '';
  historicalTokens: number;
  compactionThresholdPercent?: number | '' | undefined;
}

/** Each field that cannot be saved as it is, with what to fix, in the order the form shows them. */
export function profileFieldIssues(
  values: ProfileFieldValues,
): Partial<Record<ProfileField, string>> {
  const issues: Partial<Record<ProfileField, string>> = {};
  if (values.providerModelName.length === 0) issues.provider_model_name = '请填写模型标识';
  if (values.displayName.trim().length === 0) issues.display_name = '请填写显示名称';
  if (values.contextWindow !== '' && !(values.contextWindow > 0))
    issues.context_window = '上下文窗口要大于 0';
  if (values.maxOutputTokens !== '') {
    if (!(values.maxOutputTokens > 0)) {
      issues.max_output_tokens = '最大输出要大于 0';
    } else {
      const resolvedWindow =
        typeof values.contextWindow === 'number' && values.contextWindow > 0
          ? values.contextWindow
          : (values.effectiveWindow ?? 0);
      if (resolvedWindow > 0) {
        const limit = maxOutputTokensForWindow(resolvedWindow);
        if (values.maxOutputTokens > limit) {
          issues.max_output_tokens = `最大输出不能超过上下文窗口的 80%（当前上限 ${limit.toLocaleString('zh-CN')} token）`;
        }
      }
    }
  }
  if (
    values.compactionThresholdPercent !== undefined &&
    values.compactionThresholdPercent !== '' &&
    (!Number.isInteger(values.compactionThresholdPercent) ||
      values.compactionThresholdPercent < MIN_COMPACTION_THRESHOLD_PERCENT ||
      values.compactionThresholdPercent > MAX_COMPACTION_THRESHOLD_PERCENT)
  ) {
    issues.compaction_threshold_percent = '压缩阈值须在 25% 到 95% 之间';
  }
  if (!(values.historicalTokens >= 0)) issues.historical_tokens = '历史快照不能小于 0';
  return issues;
}
