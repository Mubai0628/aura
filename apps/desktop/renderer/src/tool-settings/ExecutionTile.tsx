import { useState } from 'react';
import { NumberRow } from '../ui/NumberRow';
import { Tile } from '../ui/SettingsPage';
import { settingsNotSaved } from './failure-words';
import type { ConfigurationOwner } from './useAgentConfiguration';

/** Core holds the ranges too; a number it refuses stays as typed, marked. */
const LIMITS = [
  {
    field: 'max_concurrent_tool_calls',
    name: '同时调用',
    hint: '所有会话合计',
    unit: '个',
    by: 1,
    min: 1,
    max: 32,
  },
  {
    field: 'default_timeout_ms',
    name: '默认时限',
    hint: '单次调用从开始运行算起',
    unit: '秒',
    by: 1000,
    min: 1,
    max: 1800,
  },
  {
    field: 'max_retries',
    name: '最大重试',
    hint: '只用于可以安全重做的调用',
    unit: '次',
    by: 1,
    min: 0,
    max: 3,
  },
  {
    field: 'max_dynamic_tool_schemas',
    name: '临时工具上限',
    hint: '一个会话里临时加载的工具',
    unit: '个',
    by: 1,
    min: 1,
    max: 4294967295,
  },
] as const;

export function ExecutionTile({ configuration }: { configuration: ConfigurationOwner }) {
  const { view, busy, commit } = configuration;
  const [failure, setFailure] = useState<{ field: string; error: string }>();
  return (
    <Tile name="执行">
      {LIMITS.map(({ field, name, hint, unit, by, min, max }) => (
        <NumberRow
          key={field}
          disabled={busy}
          hint={hint}
          invalid={failure?.field === field}
          max={max}
          min={min}
          name={name}
          unit={unit}
          value={view === undefined ? undefined : view[field] / by}
          onSave={async (value) => {
            const { error } = await commit({ [field]: value * by });
            setFailure(error === undefined ? undefined : { field, error });
            return error === undefined;
          }}
        />
      ))}
      {failure ? (
        <p role="alert">
          {settingsNotSaved(
            failure.error,
            '执行设置没有保存',
            '仍按原来的执行',
            '请检查后再保存',
            LIMITS.find(({ field }) => field === failure.field)?.name,
          )}
        </p>
      ) : null}
    </Tile>
  );
}
