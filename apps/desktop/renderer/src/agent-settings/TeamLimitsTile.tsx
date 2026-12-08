import { useState } from 'react';
import type { AgentTeamLimits, AgentTeamSettingsView } from '@aura/contracts/generated';
import { ToolIcon } from '../tool-icon';
import { NumberRow } from '../ui/NumberRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

type Field = keyof AgentTeamLimits;

const LIMITS: readonly {
  field: Field;
  name: string;
  hint?: string;
  unit: string;
  /** How many one of the unit is. */
  by: number;
  step?: number;
}[] = [
  { field: 'max_running', name: '同时运行', hint: '0 就不派出子 Agent', unit: '个', by: 1 },
  { field: 'token_budget', name: '每个的 token', unit: '万', by: 10_000, step: 0.0001 },
  { field: 'minutes_per_task', name: '每个任务用时', unit: '分', by: 1 },
  {
    field: 'cpu_percent',
    name: '命令合计 CPU',
    hint: '所有子 Agent 的命令合计',
    unit: '%',
    by: 1,
  },
];

/** How many sub-agents run at once and how far each may go. */
export function TeamLimitsTile({
  view,
  disabled,
  onSave,
}: {
  view: AgentTeamSettingsView | undefined;
  disabled: boolean;
  onSave: (limits: AgentTeamLimits) => Promise<boolean>;
}) {
  // 不限 switched off before a number is typed: nothing changes until one is.
  const [limiting, setLimiting] = useState(false);
  const changed =
    view !== undefined &&
    LIMITS.some(({ field }) => (view.limits[field] ?? null) !== (view.defaults[field] ?? null));
  return (
    <Tile
      name="子 Agent 上限"
      actions={
        changed ? (
          <Stone
            disabled={disabled}
            label="恢复默认上限"
            tip="恢复默认"
            onClick={() => {
              setLimiting(false);
              void onSave(view.defaults);
            }}
          >
            <ToolIcon name="undo-2" />
          </Stone>
        ) : null
      }
    >
      {LIMITS.map(({ field, name, hint, unit, by, step }) => {
        const tokens = field === 'token_budget';
        const value = view?.limits[field] ?? null;
        const unlimited = tokens && value === null && !limiting;
        return (
          <NumberRow
            key={field}
            disabled={disabled || unlimited}
            hint={hint}
            max={(view?.maximum[field] ?? 0) / by}
            min={(view?.minimum[field] ?? 0) / by}
            name={name}
            step={step}
            unit={unit}
            value={view === undefined ? undefined : value === null ? null : value / by}
            onSave={(next) =>
              view === undefined
                ? Promise.resolve(false)
                : onSave({ ...view.limits, [field]: Math.round(next * by) })
            }
          >
            {tokens ? (
              <button
                aria-label="token 不限"
                aria-pressed={unlimited}
                className="chip"
                disabled={disabled}
                type="button"
                onClick={() => {
                  setLimiting(unlimited);
                  if (!unlimited && view && value !== null)
                    void onSave({ ...view.limits, token_budget: null });
                }}
              >
                不限
              </button>
            ) : null}
          </NumberRow>
        );
      })}
    </Tile>
  );
}
