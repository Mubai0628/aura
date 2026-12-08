import { useState } from 'react';
import type { MemoryVaultStatus, WorkspaceId } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import type { MenuEntry } from '../ui/ContextMenu';
import { useContextMenu } from '../ui/useContextMenu';
import { ToolIcon } from '../tool-icon';
import { dayTime } from '../ui/dates';
import { Stone } from '../ui/Stone';
import { recallFailureText, recallWarming } from './memory-words';
import { MemoryDialog } from './MemoryDialog';
import { MemoryImport } from './MemoryImport';
import { MemoryTimelineView } from './MemoryTimelineView';
import { StandingNotes } from './StandingNotes';
import type { useMemory } from './useMemory';
import { useVaultActions } from './useVaultActions';
import { VaultRepairPreview } from './VaultRepairPreview';
import { VaultValidation } from './VaultValidation';

/**
 * The Vault behind the canvas in view: its name and what can be done with it. A line is added only
 * when something needs to be known.
 */
export function VaultCard({
  vault,
  workspaceId,
  name,
  onBack,
  state,
}: {
  /** Missing until Core has read it, and when it cannot. */
  vault: MemoryVaultStatus | undefined;
  workspaceId: WorkspaceId | undefined;
  name: string;
  /** Leads out of a project's memories; the global ones have nowhere to go back to. */
  onBack: (() => void) | undefined;
  state: ReturnType<typeof useMemory>;
}) {
  const request = workspaceId
    ? ({ scope: 'project', workspace_id: workspaceId } as const)
    : ({ scope: 'global', workspace_id: null } as const);
  const title = workspaceId ? '项目记忆' : '全局记忆';
  const actions = useVaultActions(request, state);
  const [reading, setReading] = useState<'standing' | 'timeline'>();
  const menu = useContextMenu();
  const { busy } = state;
  const failure = vault?.last_recall_failure;
  const entries: MenuEntry[] = [
    { label: '常驻笔记', disabled: !vault, run: () => setReading('standing') },
    { label: '最近修改与时间线', disabled: !vault, run: () => setReading('timeline') },
    'separator',
    { label: '导出 ZIP', disabled: busy || !vault?.exists, run: actions.exportVault },
    { label: '校验', disabled: busy || !vault, run: () => void actions.validate() },
    { label: '预览修复', disabled: busy || !vault, run: () => void actions.previewRepair() },
    { label: '重建索引', disabled: busy || !vault, run: () => void actions.rebuild() },
    'separator',
    { label: '刷新记忆状态', disabled: busy, run: () => void state.reload() },
  ];
  return (
    <section className="memory-vault memory-card" aria-label={title}>
      <header>
        {onBack ? (
          <span className="memory-vault-back">
            <Stone label="返回全局记忆" side="below" onClick={onBack}>
              <AppIcon name="arrow-left" />
            </Stone>
          </span>
        ) : null}
        <h3 title={vault?.directory}>{name}</h3>
        {vault ? (
          <span className="memory-count" title={`${vault.valid} 条记忆`}>
            {vault.valid}
          </span>
        ) : null}
        <Stone
          label={vault ? `打开目录 ${vault.directory}` : '打开目录'}
          tip="打开目录"
          side="below"
          disabled={busy || !vault?.exists}
          onClick={actions.openDirectory}
        >
          <ToolIcon name="folder-open" size={16} />
        </Stone>
        <Stone
          label="导入"
          side="below"
          disabled={busy || actions.importOpen}
          onClick={actions.beginImport}
        >
          <AppIcon name="import" />
        </Stone>
        <Stone
          label="更多"
          side="below"
          aria-haspopup="menu"
          onClick={(event) => {
            const box = event.currentTarget.getBoundingClientRect();
            menu.openAt(box.left, box.bottom + 4, title, entries);
          }}
        >
          <AppIcon name="more" />
        </Stone>
      </header>
      {vault && !vault.exists ? <p>写入第一条记忆时创建</p> : null}
      {vault?.invalid ? <p className="is-warning">{vault.invalid} 个无效文件</p> : null}
      {vault?.rebuilding ? <p role="status">索引正在重建，结果可能不全</p> : null}
      {/* Each Core notice already says what happened and what to do next. */}
      {vault?.watcher_error ? <p role="alert">{vault.watcher_error}。</p> : null}
      {failure ? (
        recallWarming(failure.code) ? (
          <p role="status">上次召回时本地模型还在预热，用了字面检索</p>
        ) : (
          <p role="status">
            上次辅助召回失败 · <time dateTime={failure.at}>{dayTime(failure.at)}</time> ·{' '}
            {recallFailureText(failure.code)}
          </p>
        )
      ) : null}
      {actions.notice ? <p role="status">{actions.notice}</p> : null}
      {menu.menu}
      {actions.validation ? (
        <MemoryDialog title="校验结果" onClose={actions.closeValidation}>
          <VaultValidation result={actions.validation} />
        </MemoryDialog>
      ) : null}
      {actions.preview ? (
        <MemoryDialog title="修复预览" onClose={actions.cancelRepair}>
          <VaultRepairPreview
            preview={actions.preview}
            busy={busy}
            apply={() => void actions.applyRepair()}
          />
        </MemoryDialog>
      ) : null}
      {actions.importOpen ? (
        <MemoryImport initialVault={request} call={state.call} close={actions.closeImport} />
      ) : null}
      {vault && reading === 'standing' ? (
        <MemoryDialog title="常驻笔记" onClose={() => setReading(undefined)}>
          <StandingNotes vault={request} call={state.call} />
        </MemoryDialog>
      ) : null}
      {vault && reading === 'timeline' ? (
        <MemoryDialog title="最近修改与时间线" onClose={() => setReading(undefined)}>
          <MemoryTimelineView vault={request} call={state.call} recent={vault.recent_changes} />
        </MemoryDialog>
      ) : null}
    </section>
  );
}
