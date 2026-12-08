import { useMemo } from 'react';

import { useScopedToolProjection, useScopedToolProjectionFailure } from './tool-projection-store';
import { ToolIcon } from './tool-icon';
import { ToolPackages } from './tool-packages/ToolPackages';
import { ExecutionTile } from './tool-settings/ExecutionTile';
import {
  projectionNotRead,
  SETTINGS_FILE_REJECTED,
  settingsNotRead,
  settingsNotSaved,
} from './tool-settings/failure-words';
import { ToolList } from './tool-settings/ToolList';
import { useAgentConfiguration } from './tool-settings/useAgentConfiguration';
import { useToolChoice } from './tool-settings/useToolChoice';
import { WebTile } from './tool-settings/WebTile';
import { PageAlert, SettingsPage, Tiles } from './ui/SettingsPage';
import { SkeletonRows } from './ui/SkeletonRows';
import { Stone } from './ui/Stone';
import './tool-settings/tool-settings.css';

const ROUTE = { projection_kind: 'tool_settings', projection_scope: { type: 'global' } } as const;

/** 设置 → 工具: how calls run, the web service, tool packages, and which tools sessions start with. */
export function ToolSettings() {
  // One committed snapshot and one revision for every card on this page, so saves in any order
  // work instead of the second one failing on a stale revision.
  const configuration = useAgentConfiguration();
  const { view, loadError, reload } = configuration;
  const choice = useToolChoice(configuration);
  const route = useMemo(() => ROUTE, []);
  const settings = useScopedToolProjection(route)?.payload;
  const failure = useScopedToolProjectionFailure(route);
  const issue = settings?.configuration_issue;
  return (
    <SettingsPage
      className="tool-settings"
      title="工具"
      actions={
        <Stone
          busy={choice.restoring}
          disabled={view === undefined || choice.restoring}
          label="恢复推荐的会话工具"
          side="below"
          tip="恢复推荐值"
          onClick={choice.restore}
        >
          <ToolIcon name="undo-2" />
        </Stone>
      }
    >
      {issue ? (
        <PageAlert>
          {SETTINGS_FILE_REJECTED.title}：{issue.message} {SETTINGS_FILE_REJECTED.body}
        </PageAlert>
      ) : null}
      {settings === undefined && failure !== undefined ? (
        <PageAlert>{projectionNotRead('工具设置', failure)}</PageAlert>
      ) : null}
      {view === undefined && loadError !== undefined ? (
        <PageAlert>
          {settingsNotRead(loadError, '工具设置', '现在不能修改。')}
          <button className="button" type="button" onClick={() => void reload()}>
            重新读取
          </button>
        </PageAlert>
      ) : null}
      <Tiles
        left={<ExecutionTile configuration={configuration} />}
        right={<WebTile configuration={configuration} />}
        third={<ToolPackages />}
      />
      {choice.error ? (
        <PageAlert>
          {settingsNotSaved(choice.error, '工具选择没有保存', '仍按原来的选择运行', '请稍后再试')}
        </PageAlert>
      ) : null}
      {view ? (
        <ToolList
          disabled={choice.restoring}
          fixed={choice.fixed}
          tools={view.tools}
          onToggle={choice.toggle}
        />
      ) : loadError === undefined ? (
        <SkeletonRows label="正在读取工具" />
      ) : null}
    </SettingsPage>
  );
}
