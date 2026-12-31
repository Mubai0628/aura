import type { ReasoningEffort } from '@aura/contracts/generated';
import type { InputHTMLAttributes, ReactNode } from 'react';
import type { ProfileField } from '../model-profile-fields';
import { REASONING_LABELS } from '../reasoning-effort';
import { FormRow } from '../ui/FormRow';
import { Segmented } from '../ui/Segmented';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { numberOrBlank } from './number-or-blank';
import { ALL_LEVELS, type ModelProfileDraft } from './useModelProfile';

/** What requests to a model carry: its output limit, sampling, thinking levels and images. */
export function RequestFields({
  draft,
  field,
  issueOf,
  locked,
}: {
  draft: ModelProfileDraft;
  field: (name: ProfileField, label: string) => InputHTMLAttributes<HTMLInputElement>;
  issueOf: (name: ProfileField) => ReactNode;
  locked: boolean;
}) {
  const { offered, suggestedTokens } = draft;
  return (
    <>
      <FormRow
        hint={
          draft.maxOutputLimit === undefined
            ? undefined
            : `不能超过上下文窗口的 80%（当前上限 ${draft.maxOutputLimit.toLocaleString('zh-CN')} token）`
        }
        issue={issueOf('max_output_tokens')}
        name="最大输出"
        unit="token"
      >
        <input
          {...field('max_output_tokens', '最大输出')}
          max={draft.maxOutputLimit}
          min={1}
          type="number"
          value={draft.maxOutputTokens}
          onChange={(event) => draft.setMaxOutputTokens(numberOrBlank(event.target.value))}
        />
      </FormRow>
      <FormRow
        hint="上下文超过此比例时自动压缩，默认 85%"
        issue={issueOf('compaction_threshold_percent')}
        name="压缩阈值"
        unit="%"
      >
        <input
          {...field('compaction_threshold_percent', '压缩阈值')}
          max={95}
          min={25}
          placeholder="85"
          step={1}
          type="number"
          value={draft.compactionThresholdPercent}
          onChange={(event) =>
            draft.setCompactionThresholdPercent(numberOrBlank(event.target.value))
          }
        />
      </FormRow>
      <FormRow
        hint="压缩上下文时，摘要大约写多长"
        issue={issueOf('historical_tokens')}
        name="摘要长度"
      >
        <select
          aria-label="摘要长度"
          className="small-field"
          value={draft.summaryMode}
          onChange={(event) =>
            draft.setSummaryMode(event.target.value === 'custom' ? 'custom' : 'auto')
          }
        >
          <option value="auto">自动（{suggestedTokens.toLocaleString('zh-CN')}）</option>
          <option value="custom">自定义</option>
        </select>
        {draft.summaryMode === 'custom' ? (
          <input
            {...field('historical_tokens', '自定义摘要长度')}
            min={1}
            type="number"
            value={draft.historicalTokens}
            onChange={(event) => draft.setHistoricalTokens(Number(event.target.value))}
          />
        ) : null}
      </FormRow>
      <FormRow name="Temperature">
        <input
          aria-label="Temperature"
          className="small-field"
          placeholder="可选"
          step="any"
          type="number"
          value={draft.temperature}
          onChange={(event) => draft.setTemperature(numberOrBlank(event.target.value))}
        />
      </FormRow>
      <FormRow name="Top P">
        <input
          aria-label="Top P"
          className="small-field"
          placeholder="可选"
          step="any"
          type="number"
          value={draft.topP}
          onChange={(event) => draft.setTopP(numberOrBlank(event.target.value))}
        />
      </FormRow>
      <div className="is-wide">
        <div className="setting-row" role="group" aria-label="思考档位">
          <span className="form-row-name">思考档位</span>
          <div className="chips">
            {ALL_LEVELS.map((level) => (
              <button
                key={level}
                aria-pressed={offered.includes(level)}
                className="chip"
                type="button"
                onClick={() => draft.toggleLevel(level)}
              >
                {REASONING_LABELS[level]}
              </button>
            ))}
          </div>
        </div>
        {offered.length ? (
          <ValueRow hint="新会话开始时的思考程度" name="默认思考">
            <Segmented<ReasoningEffort | 'default'>
              label="默认思考"
              options={[
                ['default', '官方默认'],
                ...offered.map((level) => [level, REASONING_LABELS[level]] as const),
              ]}
              value={draft.reasoningEffort ?? 'default'}
              onChange={(level) => draft.setReasoningEffort(level === 'default' ? null : level)}
            />
          </ValueRow>
        ) : null}
        <ValueRow hint="工具截图等图片是否发给它" name="图片输入">
          <Segmented
            label="图片输入"
            options={[
              ['auto', `自动（${draft.catalogImages ? '接收' : '不接收'}）`],
              ['yes', '接收'],
              ['no', '不接收'],
            ]}
            value={draft.imageInput === null ? 'auto' : draft.imageInput ? 'yes' : 'no'}
            onChange={(next) => draft.setImageInput(next === 'auto' ? null : next === 'yes')}
          />
        </ValueRow>
        {draft.speedModes === undefined ? null : (
          <SwitchRow
            checked={draft.allowSpeed}
            disabled={locked}
            hint="请确保你的提供商支持该模式"
            name="允许使用快速模式"
            onChange={draft.setAllowSpeed}
          />
        )}
        <SwitchRow
          checked={draft.enabled}
          disabled={locked}
          hint="在会话的模型列表里显示它"
          name="用于会话模型选择"
          onChange={draft.setEnabled}
        />
      </div>
    </>
  );
}
