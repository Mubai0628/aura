import {
  HOST_ACTION_TITLE,
  hostPlanLines,
  hostPlanValidUntil,
} from '../../../shared/host-preparation-text';
import { AppIcon } from '../app-icons';
import type { useSecurityControl } from '../security-control-store';
import { hostOperationState } from '../security/host-preparation-words';
import { ToolIcon } from '../tool-icon';
import { StateRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import './general-settings.css';

/** One isolation fact; the Windows feature it is shows beside the pointer. */
function Fact({
  name,
  technical,
  ready,
  words,
}: {
  name: string;
  technical?: string | undefined;
  /** `undefined` while it is still being read. */
  ready: boolean | undefined;
  words: readonly [yes: string, no: string];
}) {
  return (
    <StateRow
      name={<span title={technical}>{name}</span>}
      tone={ready === undefined ? 'idle' : ready ? 'ready' : 'warning'}
    >
      <span className="setting-value">
        {ready === undefined ? '正在读取…' : words[ready ? 0 : 1]}
      </span>
    </StateRow>
  );
}

/**
 * What isolation Windows gives Aura's tools. The three changes to Windows are confirmed in the
 * system's own window, each with the plan it would carry out.
 */
export function IsolationTile({ security }: { security: ReturnType<typeof useSecurityControl> }) {
  const summary = security.host?.summary;
  const operation = security.host?.active_operation;
  const request = (action: 'prepare' | 'repair' | 'remove') => () =>
    void security.requestHostPreparation(action);
  return (
    <Tile
      name="隔离"
      actions={
        operation === null ? (
          <>
            <Stone label="配置兼容环境" onClick={request('prepare')}>
              <AppIcon name="wrench" />
            </Stone>
            <Stone label="修复兼容环境" onClick={request('repair')}>
              <AppIcon name="refresh" />
            </Stone>
            <Stone label="移除 Aura 配置" tone="danger" onClick={request('remove')}>
              <ToolIcon name="trash" size={16} />
            </Stone>
          </>
        ) : undefined
      }
    >
      <Fact
        name="应用容器"
        ready={summary?.appcontainer_available}
        technical="AppContainer"
        words={['可用', '不可用']}
      />
      <Fact
        name="进程组限制"
        ready={summary?.nested_jobs_available}
        technical="嵌套 Job"
        words={['可用', '不可用']}
      />
      <Fact
        name="兼容环境"
        ready={
          summary && summary.system_drive_compatibility_ready && summary.nul_compatibility_ready
        }
        words={['就绪', '未完成']}
      />
      <StateRow name="隔离的下载" tone="idle">
        <span className="setting-value">{security.quarantine.length} 个</span>
      </StateRow>
      {operation === null || operation === undefined ? null : (
        <div aria-label="兼容环境状态" className="host-plan" role="status">
          <strong>{HOST_ACTION_TITLE[operation.action]}</strong>
          <span>{hostOperationState(operation)}</span>
          <ul>
            {hostPlanLines(operation).map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
          {operation.state === 'prepared' || operation.state === 'awaiting_elevation' ? (
            <span>{hostPlanValidUntil(operation.expires_at)}</span>
          ) : null}
        </div>
      )}
    </Tile>
  );
}
