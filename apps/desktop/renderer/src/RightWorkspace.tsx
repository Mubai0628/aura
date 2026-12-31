import type { AgentPromptInspection, PromptInspectorProjection } from '@aura/contracts/generated';
import { useId, useMemo, useRef, useState, useSyncExternalStore } from 'react';

import { AppIcon, type IconName } from './app-icons';
import type { WorkspaceNavigationItem } from './app-shell-types';
import { ConfirmationDialog } from './ConfirmationDialog';
import { Inspector } from './agent-session/Inspector';
import { useDismissablePopover } from './useDismissablePopover';
import { ProcessPanel } from './terminal/ProcessPanel';
import { TerminalHost } from './terminal/TerminalHost';
import { closeTerminalTab } from './terminal/close-terminal-tab';
import { subscribeTerminals, terminalSnapshot } from './terminal/store';
import { ReviewPanel } from './review/ReviewPanel';
import { FilesPanel } from './files/FilesPanel';
import { BrowserPanel } from './browser/BrowserPanel';
import { browserTabs } from './browser/browser-tabs';
import { pluginPanelsApi } from './plugin-panels/bridge';
import { usePanelPlugins, type PanelPlugin } from './plugin-panels/panel-plugins';
import { PluginPanel } from './plugin-panels/PluginPanel';
import { AgentTeamPanel } from './agent-team/AgentTeamPanel';
import {
  availableTools,
  tabLabels,
  MENU_TOOLS,
  TOOL_NAMES,
  toolTabs,
  useToolTabs,
  type ToolKind,
  type ToolTab,
} from './right-workspace/tool-tabs';
import { ToolTabStrip, type StripTab } from './right-workspace/ToolTabStrip';
import { TOOL_SHORTCUT_IDS } from './right-workspace/useToolShortcuts';
import { useShortcuts } from './shortcuts/shortcut-store';
import './right-workspace/right-workspace-tabs.css';

interface RightWorkspaceProps {
  visible?: boolean | undefined;
  workspaceId?: string | undefined;
  /** The workspace root on disk, to read absolute paths inside it. */
  workspaceRoot?: string | undefined;
  /** The file a message carried under a name, as a 文件 tab entry. */
  attachmentNamed?: ((name: string) => string | undefined) | undefined;
  runtimeInstanceId?: string | undefined;
  completionKey?: string | undefined;
  sessionId?: string | undefined;
  /** A sub-agent whose record is shown over the conversation: the browser shows its pages. */
  browserSessionId?: string | undefined;
  inspection?: AgentPromptInspection | undefined;
  /** Every workspace and its conversations, to name whose tasks the Inspector shows. */
  workspaces?: readonly WorkspaceNavigationItem[] | undefined;
  inspectionError?: string | undefined;
  onToggleSidebar: () => void;
  promptInspector: PromptInspectorProjection | undefined;
  /** The review page, the browser or the 多 Agent page fills the main area. */
  expanded?: boolean;
  onToggleExpanded?: (() => void) | undefined;
  closeOnEscape?: boolean;
  onOpenSession?: ((sessionId: string) => boolean) | undefined;
  /** Says what went wrong with a file action. */
  onNotify?: ((problem: string) => void) | undefined;
}

const ICONS: Record<ToolKind, IconName> = {
  review: 'review',
  terminal: 'terminal',
  process: 'activity',
  browser: 'browser',
  files: 'folder',
  agents: 'agents',
  'prompt-inspector': 'activity',
  'plugin-panel': 'puzzle',
};

function ToolChoice({ kind, onPick, role }: { kind: ToolKind; onPick: () => void; role?: string }) {
  const shortcuts = useShortcuts();
  const id = TOOL_SHORTCUT_IDS[kind];
  const shortcut = id ? shortcuts[id] : undefined;
  return (
    <button onClick={onPick} role={role} type="button">
      <AppIcon name={ICONS[kind]} />
      <span>{TOOL_NAMES[kind]}</span>
      {!shortcut ? <span /> : <kbd>{shortcut}</kbd>}
    </button>
  );
}

function PanelChoice({
  panel,
  onPick,
  role,
}: {
  panel: PanelPlugin;
  onPick: () => void;
  role?: string;
}) {
  return (
    <button onClick={onPick} role={role} title={panel.plugin} type="button">
      <AppIcon name={ICONS['plugin-panel']} />
      <span>{panel.title}</span>
      <span />
    </button>
  );
}

/**
 * The right sidebar holds the conversation's tool tabs. "+" offers every tool
 * that may open more than once and the single ones not yet open, then the panels of ready plugins
 * not yet open; a terminal you opened ends with its tab, the model's terminal keeps running when
 * its tab closes, and a plugin's panel closes with its tab.
 */
export function RightWorkspace({
  visible = true,
  workspaceId,
  workspaceRoot,
  attachmentNamed,
  runtimeInstanceId,
  completionKey,
  sessionId,
  browserSessionId,
  inspection,
  inspectionError,
  workspaces,
  onToggleSidebar,
  expanded = false,
  closeOnEscape = false,
  onToggleExpanded,
  onNotify,
  onOpenSession,
}: RightWorkspaceProps) {
  const graphSessions = useMemo(() => {
    const workspace = workspaces?.find((item) => item.id === workspaceId);
    return workspace
      ? new Set(
          workspace.sessions
            .filter((session) => session.state !== 'draft' && session.state !== 'archived')
            .map((session) => session.id),
        )
      : undefined;
  }, [workspaces, workspaceId]);
  const menuRef = useRef<HTMLDivElement>(null);
  const [menuOpen, setMenuOpen] = useDismissablePopover(menuRef);
  const [closeError, setCloseError] = useState('');
  // Tabs whose closing would end terminals the user opened: closed once the user agrees.
  const [ending, setEnding] = useState<{ tabs: ToolTab[]; terminals: number }>();
  const endingTitle = useId();
  const state = useToolTabs(sessionId);
  const records = useSyncExternalStore(subscribeTerminals, terminalSnapshot);
  const active = state.tabs.find((tab) => tab.id === state.active);
  const offered = availableTools(state);
  // A plugin's panel opens once in a conversation, like the single tools.
  const panels = usePanelPlugins(menuOpen || active === undefined).filter(
    ({ plugin }) => !state.tabs.some((tab) => tab.kind === 'plugin-panel' && tab.plugin === plugin),
  );
  const files = useMemo(
    () =>
      workspaceId && sessionId
        ? {
            session: sessionId,
            workspace: workspaceId,
            root: workspaceRoot ?? '',
            notify: (problem: string) => onNotify?.(problem),
            attachmentNamed,
          }
        : undefined,
    [sessionId, workspaceId, workspaceRoot, onNotify, attachmentNamed],
  );

  const open = (kind: ToolKind) => {
    if (sessionId) toolTabs.open(sessionId, kind);
    setMenuOpen(false);
  };
  const openPanel = (panel: PanelPlugin) => {
    if (sessionId) toolTabs.openPanel(sessionId, panel.plugin, panel.title);
    setMenuOpen(false);
  };
  const close = async (tab: ToolTab) => {
    if (!sessionId) return;
    setCloseError('');
    if (tab.kind === 'terminal') {
      const failure = await closeTerminalTab(sessionId, tab);
      if (failure) setCloseError(failure);
    } else {
      // The browser's pages end with its tab, and so does a plugin's panel.
      if (tab.kind === 'browser') browserTabs.closeAll(sessionId);
      if (tab.kind === 'plugin-panel' && tab.plugin !== undefined)
        void pluginPanelsApi()?.command({ kind: 'close', sessionId, plugin: tab.plugin });
      toolTabs.close(sessionId, tab.id);
    }
  };
  const recordOf = (tab: ToolTab) =>
    tab.terminalId ? records.find((item) => item.view.terminal_id === tab.terminalId) : undefined;
  const labelled: StripTab[] = tabLabels(state).map(({ tab, label }) => {
    const record = recordOf(tab);
    const model = record?.view.owner === 'agent';
    return {
      tab,
      label: record?.view.owner === 'agent' ? record?.view.title || '模型终端' : label,
      icon: model ? 'model' : ICONS[tab.kind],
      title: record
        ? record.view.shell === 'cmd'
          ? 'CMD'
          : 'PowerShell 7'
        : (tab.plugin ?? tab.file),
      givesWay: model,
    };
  });
  const closeAll = async (tabs: ToolTab[]) => {
    for (const tab of tabs) await close(tab);
  };
  // A terminal the user opened ends with its tab: closing several asks first.
  const closeMany = (tabs: ToolTab[]) => {
    const terminals = tabs.filter((tab) => {
      if (tab.kind !== 'terminal') return false;
      const record = recordOf(tab);
      return record ? record.view.owner !== 'agent' && !record.view.end : true;
    }).length;
    if (terminals) setEnding({ tabs, terminals });
    else void closeAll(tabs);
  };

  return (
    <aside
      aria-label="右侧工作区"
      className="right-workspace"
      data-panel={active?.kind ?? 'empty'}
      id="right-workspace"
      onKeyDown={(event) => {
        if (
          closeOnEscape &&
          event.key === 'Escape' &&
          !event.defaultPrevented &&
          !menuOpen &&
          !ending &&
          event.target instanceof Node &&
          event.currentTarget.contains(event.target)
        ) {
          event.preventDefault();
          onToggleSidebar?.();
        }
      }}
    >
      <div className="right-workspace-toolbar">
        <ToolTabStrip
          tabs={labelled}
          active={state.active}
          onActivate={(tab) => sessionId && toolTabs.activate(sessionId, tab.id)}
          onClose={(tab) => void close(tab)}
          onCloseMany={closeMany}
        />
        <div className="right-workspace-actions">
          <div className="tool-menu-anchor" ref={menuRef}>
            <button
              aria-expanded={menuOpen}
              aria-haspopup="menu"
              aria-label="打开工具"
              className="icon-button tool-add-button"
              onClick={() => setMenuOpen((value) => !value)}
              type="button"
            >
              <AppIcon name="plus" />
            </button>
            {menuOpen ? (
              <div aria-label="选择工具" className="tool-picker" role="menu">
                {offered.map((kind) => (
                  <ToolChoice key={kind} kind={kind} onPick={() => open(kind)} role="menuitem" />
                ))}
                {panels.length > 0 && offered.length > 0 ? (
                  <div className="tool-picker-separator" role="separator" />
                ) : null}
                {panels.map((panel) => (
                  <PanelChoice
                    key={panel.plugin}
                    panel={panel}
                    onPick={() => openPanel(panel)}
                    role="menuitem"
                  />
                ))}
              </div>
            ) : null}
          </div>
          <button
            aria-label="关闭右侧边栏"
            className="icon-button right-sidebar-toggle"
            onClick={onToggleSidebar}
            type="button"
          >
            <AppIcon name="sidebar-right" />
          </button>
        </div>
      </div>
      {closeError ? (
        <p className="right-workspace-error" role="alert">
          {closeError}
        </p>
      ) : null}
      {ending ? (
        <ConfirmationDialog
          busy={false}
          confirmLabel="关闭并结束终端"
          description={`这些标签里有 ${ending.terminals} 个你打开的终端，关闭后终端会结束，里面正在运行的命令也会停止。`}
          onCancel={() => setEnding(undefined)}
          onConfirm={() => {
            const tabs = ending.tabs;
            setEnding(undefined);
            void closeAll(tabs);
          }}
          title="关闭标签并结束终端？"
          titleId={endingTitle}
        />
      ) : null}

      <TerminalHost
        sessionId={sessionId}
        tabs={state.tabs}
        activeTab={state.active}
        visible={visible && active?.kind === 'terminal'}
      />
      {/* Every 文件 tab stays mounted, hidden while another is shown: it keeps its place. */}
      {files
        ? state.tabs
            .filter((tab) => tab.kind === 'files')
            .map((tab) => (
              <FilesPanel
                key={tab.id}
                scope={files}
                tab={tab}
                visible={visible && tab.id === state.active}
                refreshKey={completionKey}
              />
            ))
        : null}
      {active === undefined ? (
        <div className="right-shortcuts">
          {MENU_TOOLS.map((kind) => (
            <ToolChoice key={kind} kind={kind} onPick={() => open(kind)} />
          ))}
          {panels.length > 0 ? <div className="tool-picker-separator" role="separator" /> : null}
          {panels.map((panel) => (
            <PanelChoice key={panel.plugin} panel={panel} onPick={() => openPanel(panel)} />
          ))}
        </div>
      ) : active.kind === 'terminal' ? null : active.kind === 'files' ? (
        files ? null : (
          <p className="right-panel-empty">选择会话后查看其工作区的文件。</p>
        )
      ) : active.kind === 'process' ? (
        <ProcessPanel
          sessionId={sessionId}
          onViewTerminal={(id) => sessionId && toolTabs.showTerminal(sessionId, id)}
        />
      ) : active.kind === 'review' ? (
        !visible ? null : workspaceId && sessionId ? (
          <ReviewPanel
            key={`${workspaceId}:${sessionId}:${runtimeInstanceId ?? ''}`}
            workspaceId={workspaceId}
            sessionId={sessionId}
            completionKey={completionKey}
            expanded={expanded}
            onToggleExpanded={onToggleExpanded}
            onClose={() => toolTabs.close(sessionId, active.id)}
          />
        ) : (
          <p className="right-panel-empty">选择会话后查看其工作区的改动。</p>
        )
      ) : active.kind === 'agents' ? (
        sessionId ? (
          <AgentTeamPanel
            activeSessions={graphSessions}
            expanded={expanded}
            key={sessionId}
            onToggleExpanded={onToggleExpanded}
            onOpenSession={onOpenSession}
            sessionId={sessionId}
            visible={visible}
          />
        ) : (
          <p className="right-panel-empty">选择会话后查看它的子 Agent。</p>
        )
      ) : active.kind === 'prompt-inspector' ? (
        <Inspector view={inspection} error={inspectionError} workspaces={workspaces} />
      ) : active.kind === 'browser' ? (
        sessionId ? (
          <BrowserPanel
            expanded={expanded}
            key={browserSessionId ?? sessionId}
            onToggleExpanded={onToggleExpanded}
            sessionId={browserSessionId ?? sessionId}
            visible={visible}
          />
        ) : (
          <p className="right-panel-empty">选择会话后使用浏览器。</p>
        )
      ) : active.kind === 'plugin-panel' ? (
        sessionId && active.plugin !== undefined ? (
          <PluginPanel
            key={`${sessionId}:${active.plugin}`}
            plugin={active.plugin}
            sessionId={sessionId}
            visible={visible}
          />
        ) : null
      ) : null}
    </aside>
  );
}
