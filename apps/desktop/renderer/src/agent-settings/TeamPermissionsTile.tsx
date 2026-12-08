import type { AgentTeamPermissions } from '@aura/contracts/generated';
import { FULL_ACCESS_DELETES } from '../security/full-access-notice';
import { ToolIcon } from '../tool-icon';
import { GuardedChoice } from '../ui/GuardedChoice';
import { SwitchRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

type Mode = AgentTeamPermissions['worktree_mode'];

const MODES = [
  ['read_only', '只读'],
  ['workspace_read_write', '读写'],
  ['full_access', '完全'],
] as const satisfies readonly (readonly [Mode, string])[];

const PLACES = [
  { field: 'worktree_mode', name: '有工作副本', hint: '在自己的工作副本里做事的' },
  { field: 'shared_mode', name: '共用工作区', hint: '和主 Agent 在同一个工作区的' },
] as const;

const PRESETS = [
  { field: 'allow_deletions', name: '命令删除文件' },
  { field: 'allow_outside_writes', name: '命令写工作区以外' },
  { field: 'allow_downloads', name: '下载' },
] as const;

const FIELDS = [
  'worktree_mode',
  'shared_mode',
  'allow_deletions',
  'allow_outside_writes',
  'allow_downloads',
  'main_agent_approves',
] as const satisfies readonly (keyof AgentTeamPermissions)[];

/**
 * What a new sub-agent may do, with a worktree of its own or in the conversation's workspace;
 * what its commands may do without asking; and whether the main agent answers its questions
 * first. 完全访问 is asked about before it is saved.
 */
export function TeamPermissionsTile({
  permissions,
  defaults,
  disabled,
  onSave,
}: {
  permissions: AgentTeamPermissions | undefined;
  defaults: AgentTeamPermissions | undefined;
  disabled: boolean;
  onSave: (permissions: AgentTeamPermissions) => void;
}) {
  const change = (next: Partial<AgentTeamPermissions>) => {
    if (permissions !== undefined) onSave({ ...permissions, ...next });
  };
  const changed =
    permissions !== undefined &&
    defaults !== undefined &&
    FIELDS.some((field) => permissions[field] !== defaults[field]);
  return (
    <Tile
      name="子 Agent 权限"
      actions={
        changed ? (
          <Stone
            disabled={disabled}
            label="恢复默认权限"
            tip="恢复默认"
            onClick={() => onSave(defaults)}
          >
            <ToolIcon name="undo-2" />
          </Stone>
        ) : null
      }
    >
      {PLACES.map(({ field, name, hint }) => (
        <GuardedChoice
          key={field}
          about={`新开的子 Agent 可联网，并在已授权范围内修改或删除文件。${FULL_ACCESS_DELETES}`}
          ask={`${name}的默认完全访问？`}
          disabled={disabled}
          guarded="full_access"
          hint={hint}
          name={name}
          options={MODES}
          value={permissions?.[field]}
          yes="启用完全访问"
          onChange={(mode) => change({ [field]: mode })}
        />
      ))}
      <div className="setting-rule">不用问</div>
      {PRESETS.map(({ field, name }) => (
        <SwitchRow
          key={field}
          checked={permissions?.[field]}
          disabled={disabled}
          name={name}
          onChange={(on) => change({ [field]: on })}
        />
      ))}
      <div className="setting-rule">审批</div>
      <SwitchRow
        checked={permissions?.main_agent_approves}
        disabled={disabled}
        hint="子 Agent 的请求先由主 Agent 决定"
        name="主 Agent 代批"
        onChange={(main_agent_approves) => change({ main_agent_approves })}
      />
    </Tile>
  );
}
