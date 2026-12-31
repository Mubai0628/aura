import { SessionApprovalTray } from './security/SessionApprovalTray';
import type { useSecurityControl } from './security-control-store';
import { RuntimeReadinessCard } from './RuntimeReadinessCard';
import { ProjectionCompatibilityNotice } from './ProjectionCompatibilityNotice';
import type { PermissionMode, PermissionModeTransition } from '@aura/contracts/generated';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { AppIcon } from './app-icons';
import { CoreWaitingNotice } from './core-waiting';
import type { SessionNavigationItem, WorkspaceNavigationItem } from './app-shell-types';
import { otherConversations } from './composer-references/conversations';
import { Conversation } from './agent-session/Conversation';
import type { BranchMade } from './agent-session/branch';
import { ActivityNoteStack } from './ActivityNoteStack';
import { keepSidebarRatio } from './activity/sidebar-ratio';
import { useAgentSession } from './agent-session/useAgentSession';
import { useLatestInspection } from './agent-session/useLatestInspection';
import { usePromptInspection } from './agent-session/usePromptInspection';
import { InboxPanel } from './agent-session/InboxPanel';
import { ActivePeerWork } from './agent-team/peer/ActivePeerWork';
import { ContextRemediation } from './agent-session/ContextRemediation';
import { QueryForm } from './agent-session/query/QueryForm';
import { SensitiveInputPanel } from './terminal/SensitiveInputPanel';
import { useSessionActivity } from './session-activity';
import { stopFailureMessage, stopStillEnding } from './agent-session/user-message';
import { StoppingRunContext } from './agent-session/stopping';
import { rememberFirstTitle } from './agent-session/session-titles';
import type { SessionModelBinding } from '@aura/contracts/generated';
import { ApprovalPanel } from './agent-session/ApprovalPanel';
import { SubagentApprovals } from './agent-team/SubagentApprovals';
import { AgentTeamActivity } from './agent-team/AgentTeamActivity';
import { AgentRecord } from './agent-team/AgentRecord';
import { useFocusedAgent } from './agent-team/team-focus';
import { useAgentTeam } from './agent-team/team-store';
import { BrowserAssist } from './browser/BrowserAssist';
import { hostBrowser } from './browser/browser-tabs';
import { ChromeSessionStrip } from './chrome/ChromeSessionStrip';
import { ComputerControlling } from './computer/ComputerControlling';
import { desktopState, useComputerControlling } from './computer/useComputerControlling';
import './agent-session/agent-session.css';
import { useModelProjectionError, useScopedModelProjection } from './model-projection-store';
import type { NotificationInput } from './notification-center-store';
import { continuationHeads } from './agent-session/turn-continuation';
import { ResizableComposer } from './ResizableComposer';
import { RightWorkspace } from './RightWorkspace';
import { GoalDock } from './goal/GoalDock';
import { TodoDock } from './todo/TodoDock';
import { AgentToolActivityCard } from './AgentToolActivityCard';
import { useUiSettings } from './ui-settings-store';
import { DIVIDER_WIDTH } from './pane-slide';
import { MIN_RIGHT_PANEL_WIDTH, readWorkspaceLayoutPreferences } from './ui-preferences';
import { rightSidebarNeedsFullArea } from './workspace-layout-state';
import { WorkspaceSplitPane } from './WorkspaceSplitPane';
import { useToolShortcuts } from './right-workspace/useToolShortcuts';
import { useWindowShortcuts } from './shortcuts/useShortcut';
import { toolTabs, useToolTabs, type ToolKind } from './right-workspace/tool-tabs';
import { FileLinkContext } from './files/file-links';
import { carriedByName } from './files/carried-menu';
import { carriedZips, zipEntryFinder } from './files/zip-entries';
import { ConversationAttachments } from './composer-attachments/ConversationAttachments';
import { useComposerDockClearance } from './agent-session/useComposerDockClearance';
import { BRANCH_MODEL_NOT_KEPT } from './session-lifecycle/failure-words';

interface WorkspaceViewProps {
  workspaceId: string;
  /** The workspace root on disk: absolute paths inside it open as workspace files. */
  workspaceRoot: string;
  demoMode: boolean;
  onOpenModelSettings: () => void;
  /** `/tools` and `/memory`. */
  onOpenSettings?: ((section: 'tools' | 'memory' | 'general') => void) | undefined;
  /** Opens the session grant dialog. It is owned by App so that re-creating
   * this view can never mount a second modal layer. */
  onOpenSecuritySettings: () => void;
  security: ReturnType<typeof useSecurityControl>;
  onSetPermissionMode: (mode: PermissionMode) => Promise<void>;
  permissionMode: PermissionMode | undefined;
  permissionTransition?: PermissionModeTransition | undefined;
  rightPanelOpen: boolean;
  rightPanelExplicit?: boolean;
  rightPanelWidth: number;
  runtimeNotice:
    | {
        message: string;
        title: string;
        tone: 'danger' | 'muted' | 'success' | 'warning';
      }
    | undefined;
  selectedSession: SessionNavigationItem;
  setRightPanelOpen: (open: boolean) => void;
  setRightPanelWidth: (width: number) => void;
  writeRightPanelWidth: (width: number) => void;
  /** App's notifications, the one list on screen. */
  onNotify: (notification: NotificationInput) => void;
  /**
   * Opens a conversation of this workspace — a branch just made, or the one a branch came
   * from. With `mustExist`, nothing is opened and `false` is returned when it no longer exists.
   */
  onOpenSession?: ((sessionId: string, mustExist: boolean) => boolean) | undefined;
  /** Every workspace and its conversations, to name whose tasks the Inspector shows. */
  workspaces?: readonly WorkspaceNavigationItem[] | undefined;
}

export function WorkspaceView({
  workspaceId,
  workspaceRoot,
  demoMode,
  onOpenModelSettings,
  onOpenSettings,
  onOpenSecuritySettings,
  security,
  onSetPermissionMode,
  permissionMode,
  permissionTransition,
  rightPanelOpen,
  rightPanelExplicit = false,
  rightPanelWidth,
  runtimeNotice,
  selectedSession,
  setRightPanelOpen,
  setRightPanelWidth,
  writeRightPanelWidth,
  onNotify: publishNotification,
  onOpenSession,
  workspaces,
}: WorkspaceViewProps) {
  const conversationViewportRef = useRef<HTMLDivElement>(null);
  const [conversationViewport, setConversationViewport] = useState<HTMLDivElement | null>(null);
  const attachConversationViewport = useCallback((node: HTMLDivElement | null) => {
    conversationViewportRef.current = node;
    setConversationViewport(node);
  }, []);
  const conversationCanvasRef = useRef<HTMLDivElement>(null);
  const [flightHost, setFlightHost] = useState<HTMLDivElement | null>(null);
  const conversationColumnRef = useRef<HTMLDivElement>(null);
  const dockRef = useRef<HTMLDivElement>(null);
  useComposerDockClearance(dockRef, conversationViewportRef);
  const agent = useAgentSession(selectedSession.id);
  // A sub-agent picked on the 多 Agent page shows in the main area, over this conversation.
  const focusedAgent = useFocusedAgent(selectedSession.id);
  const focusedMember = useAgentTeam(
    focusedAgent === undefined ? undefined : selectedSession.id,
    true,
  )?.members.find((member) => member.agent === focusedAgent);
  const focusedSession = focusedMember?.session_id;
  // While its record is shown here, the sub-agent's pages show in this conversation's browser.
  useEffect(
    () =>
      focusedSession === undefined ? undefined : hostBrowser(focusedSession, selectedSession.id),
    [focusedSession, selectedSession.id],
  );
  /** The conversation's latest turn: when it ended, and what the 近期活动 card reads again on. */
  const fullTurns = agent.fullTurns ?? agent.projection?.turns;
  const lastTurn = agent.latestTurn ?? agent.projection?.turns.at(-1);
  const [toolCompletion, setToolCompletion] = useState('');
  const latestInspection = useLatestInspection(agent.projection);
  const active = agent.projection?.active;
  /** The run a 停止 was asked for; `waiting` until Core has answered. */
  const [stopRequest, setStopRequest] = useState<{ run: string; waiting: boolean }>();
  /** The active run while its 停止 is under way; nothing once that run has ended. */
  const stopping = active && stopRequest?.run === active.run.agent_run_id ? stopRequest : undefined;
  const [compactTools, setCompactTools] = useState(() => {
    if (typeof document === 'undefined') return false;
    const existingMain = document.querySelector<HTMLElement>('.workspace-shell > .workspace-main');
    let stageWidth = existingMain?.clientWidth ?? 0;
    if (stageWidth <= 0) {
      const rootWidth = document.documentElement.clientWidth;
      if (rootWidth > 0) {
        const prefs = readWorkspaceLayoutPreferences();
        stageWidth = rootWidth - (prefs.leftPanelOpen ? prefs.leftPanelWidth + DIVIDER_WIDTH : 0);
      }
    }
    if (stageWidth <= 0) return false;
    return rightSidebarNeedsFullArea(false, stageWidth - MIN_RIGHT_PANEL_WIDTH - DIVIDER_WIDTH);
  });
  const [combinedSidebarWidthRatio, setCombinedSidebarWidthRatio] = useState(0);
  const selectorRoute = useMemo(
    () =>
      ({
        projection_kind: 'session_model_selector',
        projection_scope: { session_id: selectedSession.id, type: 'session' },
      }) as const,
    [selectedSession.id],
  );
  const selectorChange = useScopedModelProjection(selectorRoute, demoMode);
  const debugInformation = useUiSettings().settings.show_debug_information;
  const selectorError = useModelProjectionError(selectorRoute, demoMode);
  const [bindingReceipt, setBindingReceipt] = useState<{
    binding: SessionModelBinding;
    runtimeId: string;
  }>();
  const confirmedBinding =
    bindingReceipt?.runtimeId === selectorChange?.runtime_instance_id
      ? bindingReceipt?.binding
      : undefined;
  const rawSelector = selectorChange?.payload;
  const modelSelector = useMemo(
    () =>
      rawSelector &&
      confirmedBinding &&
      confirmedBinding.session_id === selectedSession.id &&
      BigInt(confirmedBinding.binding_revision) > BigInt(rawSelector.binding_revision)
        ? {
            ...rawSelector,
            binding_revision: confirmedBinding.binding_revision,
            selected_model_profile_id: confirmedBinding.model_profile_id,
          }
        : rawSelector,
    [rawSelector, confirmedBinding, selectedSession.id],
  );
  const controlling = useComputerControlling(demoMode ? undefined : selectedSession.id, {
    activeTurn: active?.turn.turn_task_id,
    modelId: modelSelector?.selected_model_profile_id ?? undefined,
    onChanged: agent.refresh,
  });
  const desktop = desktopState(controlling.apps);
  const waiting = useSessionActivity().get(selectedSession.id) === 'waiting';
  const peerNames = new Map(
    workspaces
      ?.find((workspace) => workspace.id === workspaceId)
      ?.sessions.map((session) => [session.id, session.title]),
  );
  // A file action that did not happen (copy a path, open a file, show it) says so.
  const notifyFileProblem = useCallback(
    (problem: string) =>
      publishNotification({
        dedupeKey: `file-action:${problem}`,
        title: '文件操作未完成',
        message: problem,
        tone: 'warning',
      }),
    [publishNotification],
  );
  const stop = async () => {
    if (!active || stopping?.waiting) return;
    const run = active.run.agent_run_id;
    // Core answers once the run has really stopped; the page says so from the click on.
    setStopRequest({ run, waiting: true });
    try {
      const result = await window.aura.v1.cancelAgentRun({
        session_id: selectedSession.id,
        agent_run_id: run,
      });
      // A stop whose last step is still ending stays one and may be asked again; any other
      // refusal means the run did not stop.
      setStopRequest(
        result.ok || stopStillEnding(result.error) ? { run, waiting: false } : undefined,
      );
      if (!result.ok) {
        publishNotification({
          dedupeKey: `agent-stop:${active.run.agent_run_id}`,
          title: stopStillEnding(result.error) ? '正在停止' : '停止未确认',
          message: stopFailureMessage(result.error),
          tone: stopStillEnding(result.error) ? 'warning' : 'danger',
        });
      }
    } catch {
      setStopRequest(undefined);
      publishNotification({
        dedupeKey: `agent-stop:${active.run.agent_run_id}`,
        title: '停止未确认',
        message:
          '与服务的连接中断了，没能确认这一轮是否停下。连接恢复后请查看任务状态，仍在运行就再点一次“停止”。',
        tone: 'danger',
      });
    } finally {
      agent.refresh();
    }
  };
  const selectModel = useCallback(
    async (modelProfileId: string) => {
      if (modelSelector === undefined) return;
      const result = await window.aura.v1.setSessionModelBinding({
        expected_revision: modelSelector.binding_revision,
        model_profile_id: modelProfileId,
        session_id: modelSelector.session_id,
      });
      // The picker says why from the code and details, so they go with the error.
      if (!result.ok)
        throw Object.assign(new Error(result.error.message), {
          code: result.error.code,
          details: result.error.details,
        });
      if (result.value.value && selectorChange)
        setBindingReceipt({
          binding: result.value.value,
          runtimeId: selectorChange.runtime_instance_id,
        });
    },
    [modelSelector, selectorChange],
  );
  const requestOpenRightSidebar = useCallback(() => {
    setRightPanelOpen(true);
  }, [setRightPanelOpen]);
  const closeRightSidebar = useCallback(() => {
    setRightPanelOpen(false);
  }, [setRightPanelOpen]);
  // A link or a shortcut shows the tool's latest tab in this conversation, or opens one.
  const sessionId = selectedSession.id;
  /** The header's place for the 近期活动 entry, once it is on the page. */
  const [activitySlot, setActivitySlot] = useState<HTMLDivElement | null>(null);
  const openRightPanel = useCallback(
    (kind: ToolKind) => {
      toolTabs.show(sessionId, kind);
      requestOpenRightSidebar();
    },
    [requestOpenRightSidebar, sessionId],
  );
  const openTabs = useToolTabs(sessionId);
  const rightPanel = openTabs.tabs.find((tab) => tab.id === openTabs.active)?.kind ?? 'empty';
  const rightSidebarVisible = rightPanelOpen && (rightPanelExplicit || !compactTools);
  const {
    inspection,
    error: inspectionError,
    openLatest,
  } = usePromptInspection(
    sessionId,
    agent.projection?.runtime_instance_id,
    latestInspection,
    rightSidebarVisible && rightPanel === 'prompt-inspector',
    () => openRightPanel('prompt-inspector'),
  );
  const promptInspector = inspection?.projection;
  useToolShortcuts(openRightPanel);
  useWindowShortcuts({
    stopTask: () => {
      if (active && !stopping?.waiting) void stop();
    },
    focusComposer: () => {
      document.getElementById('aura-composer')?.focus();
    },
    openContextInspector: () => {
      openLatest();
    },
  });
  // A link in the conversation ("查看终端") shows its tab in the sidebar, opening the sidebar.
  useEffect(
    () =>
      toolTabs.onReveal((session) => {
        if (session === sessionId) requestOpenRightSidebar();
      }),
    [requestOpenRightSidebar, sessionId],
  );
  // The review page can fill the main area while it is the sidebar's open tab; so can the browser
  // and the 多 Agent page.
  const [expandedPanel, setExpandedPanel] = useState<string>();
  // Keep FileLinkContext stable across 250ms polling and paging so InlineCode/VisibleLink never
  // churn on every tick; look up attachments and zips lazily from the latest loaded turns.
  const fullTurnsRef = useRef(fullTurns);
  useLayoutEffect(() => {
    fullTurnsRef.current = fullTurns;
  }, [fullTurns]);
  const carriedCacheRef = useRef<{
    turns: typeof fullTurns;
    named: Map<string, string>;
  }>({ turns: undefined, named: new Map() });
  const zipCacheRef = useRef<{
    sessionId: string;
    turns: typeof fullTurns;
    finder: ((link: string) => Promise<string | undefined>) | undefined;
  }>({ sessionId, turns: undefined, finder: undefined });
  const attachmentNamed = useCallback((name: string) => {
    const turns = fullTurnsRef.current;
    if (carriedCacheRef.current.turns !== turns) {
      carriedCacheRef.current = {
        turns,
        named: carriedByName(
          (turns ?? []).flatMap(
            (turn) => (turn.user_messages as typeof turn.user_messages | undefined) ?? [],
          ),
        ),
      };
    }
    return carriedCacheRef.current.named.get(name);
  }, []);
  const zipEntryNamed = useCallback(
    async (link: string) => {
      const turns = fullTurnsRef.current;
      if (zipCacheRef.current.sessionId !== sessionId || zipCacheRef.current.turns !== turns) {
        const zips = carriedZips(
          (turns ?? []).flatMap(
            (turn) => (turn.user_messages as typeof turn.user_messages | undefined) ?? [],
          ),
        );
        zipCacheRef.current = {
          sessionId,
          turns,
          finder: zipEntryFinder(zips, sessionId),
        };
      }
      return zipCacheRef.current.finder?.(link);
    },
    [sessionId],
  );
  const fileLinks = useMemo(
    () => ({
      session: sessionId,
      workspace: workspaceId ?? '',
      root: workspaceRoot,
      notify: notifyFileProblem,
      attachmentNamed,
      zipEntryNamed,
    }),
    [sessionId, workspaceId, workspaceRoot, notifyFileProblem, attachmentNamed, zipEntryNamed],
  );
  const panelExpanded =
    !compactTools &&
    expandedPanel === rightPanel &&
    (rightPanel === 'review' || rightPanel === 'browser' || rightPanel === 'agents');
  const rightExpanded = rightSidebarVisible && (compactTools || panelExpanded);
  const handleResponsiveCandidateWidth = useCallback(
    (width: number) => setCompactTools((previous) => rightSidebarNeedsFullArea(previous, width)),
    [],
  );
  const handleConversationBranched = useCallback(
    (made: BranchMade) => {
      if (!onOpenSession) return;
      void onOpenSession(made.session_id, false);
      if (made.modelNotKept)
        publishNotification({
          dedupeKey: `branch-model:${made.session_id}`,
          title: '分支没有沿用原来的模型',
          message: BRANCH_MODEL_NOT_KEPT,
          tone: 'warning',
        });
    },
    [onOpenSession, publishNotification],
  );
  const handleConversationOpenSession = useCallback(
    (id: string) => onOpenSession?.(id, true) ?? false,
    [onOpenSession],
  );

  return (
    <WorkspaceSplitPane
      onCloseRightSidebar={closeRightSidebar}
      onCombinedSidebarWidthRatioChange={(ratio) =>
        setCombinedSidebarWidthRatio((kept) => keepSidebarRatio(kept, ratio))
      }
      onRequestOpenRightSidebar={requestOpenRightSidebar}
      onResponsiveCandidateWidthChange={handleResponsiveCandidateWidth}
      onRightPanelWidthChange={setRightPanelWidth}
      onRightPanelWidthCommit={writeRightPanelWidth}
      right={
        <RightWorkspace
          visible={rightSidebarVisible}
          workspaceId={workspaceId}
          workspaceRoot={workspaceRoot}
          runtimeInstanceId={agent.projection?.runtime_instance_id}
          completionKey={toolCompletion}
          sessionId={selectedSession.id}
          browserSessionId={focusedMember?.session_id}
          onOpenSession={(sessionId) => onOpenSession?.(sessionId, true) ?? false}
          onToggleSidebar={closeRightSidebar}
          expanded={rightExpanded}
          closeOnEscape={compactTools}
          onToggleExpanded={
            compactTools
              ? undefined
              : () => setExpandedPanel((value) => (value === rightPanel ? undefined : rightPanel))
          }
          promptInspector={promptInspector}
          inspection={inspection}
          inspectionError={inspectionError}
          workspaces={workspaces}
          onNotify={notifyFileProblem}
          attachmentNamed={attachmentNamed}
        />
      }
      rightPanel={rightPanel}
      rightCompact={compactTools}
      rightExpanded={rightExpanded}
      rightPanelWidth={rightPanelWidth}
      rightSidebarVisible={rightSidebarVisible}
    >
      <ConversationAttachments
        key={selectedSession.id}
        className="conversation-workspace"
        draftKey={selectedSession.id}
        inert={rightExpanded}
      >
        <header className="conversation-header" inert={focusedMember !== undefined}>
          <h2>{selectedSession.title || '新会话'}</h2>
          <div className="conversation-header-actions">
            {/* A narrow window's 近期活动 entry sits here, beside the title. */}
            <div className="activity-entry-slot" ref={setActivitySlot} />
            <button
              aria-label="打开文件工具区"
              className="icon-button compact-tools-button"
              onClick={() => openRightPanel('files')}
              type="button"
            >
              <AppIcon name="folder" />
            </button>
          </div>
        </header>

        <div
          className="conversation-canvas"
          inert={focusedMember !== undefined}
          ref={(node) => {
            conversationCanvasRef.current = node;
            setFlightHost(node);
          }}
        >
          <div className="conversation-scroll" ref={attachConversationViewport}>
            {runtimeNotice === undefined ? null : (
              <div className={`runtime-notice notice-${runtimeNotice.tone}`} role="alert">
                <AppIcon name="activity" />
                <span>
                  <strong>{runtimeNotice.title}</strong>
                  {runtimeNotice.message}
                </span>
              </div>
            )}
            <ProjectionCompatibilityNotice surface="workspace" sessionId={selectedSession.id} />
            {/* For debugging only, while 设置 → 通用 → 显示调试信息 is on. */}
            {debugInformation ? <RuntimeReadinessCard /> : null}
            {demoMode || !debugInformation ? null : (
              <AgentToolActivityCard
                key={selectedSession.id}
                sessionId={selectedSession.id}
                currentMode={permissionMode}
                runtimeId={agent.projection?.runtime_instance_id}
              />
            )}

            <div className="conversation-column" ref={conversationColumnRef}>
              <FileLinkContext.Provider value={fileLinks}>
                <StoppingRunContext.Provider value={stopping?.run}>
                  <Conversation
                    sessionId={selectedSession.id}
                    onToolCompleted={setToolCompletion}
                    projection={agent.projection}
                    latestTurn={lastTurn}
                    loading={agent.loading}
                    error={agent.error}
                    viewportRef={conversationViewportRef}
                    viewportElement={conversationViewport}
                    flightHost={flightHost}
                    onChanged={agent.refresh}
                    onWatchTurnMemory={demoMode ? undefined : agent.watchTurnMemory}
                    loadOlder={agent.loadOlder}
                    loadNewer={agent.loadNewer}
                    hasNewerTurns={agent.hasNewerTurns}
                    newerCursor={agent.newerCursor}
                    jumpToLatest={agent.jumpToLatest}
                    totalTurnsCount={agent.totalTurnsCount}
                    windowStart={agent.windowStart}
                    loadTurnOlder={agent.loadTurnOlder}
                    dynamicallyLoadedSteps={agent.dynamicallyLoadedSteps}
                    dynamicallyLoadedUsers={agent.dynamicallyLoadedUsers}
                    title={selectedSession.title}
                    onBranched={onOpenSession && !demoMode ? handleConversationBranched : undefined}
                    onOpenSession={onOpenSession ? handleConversationOpenSession : undefined}
                  />
                </StoppingRunContext.Provider>
              </FileLinkContext.Provider>
            </div>
          </div>

          {demoMode ? null : (
            <ActivityNoteStack
              combinedSidebarWidthRatio={combinedSidebarWidthRatio}
              conversationColumnRef={conversationColumnRef}
              viewportRef={conversationCanvasRef}
              entrySlot={activitySlot}
              computer={<ComputerControlling controlling={controlling} />}
              agents={
                <AgentTeamActivity
                  sessionId={selectedSession.id}
                  onOpen={() => openRightPanel('agents')}
                />
              }
              controlling={desktop.controlled}
              takenOver={desktop.takenOver}
              childDesktop={controlling.apps.some((app) => app.mode === 'child_session')}
              goal={
                <GoalDock
                  goal={
                    lastTurn?.goal ??
                    (agent.projection?.mode_episode?.mode === 'goal'
                      ? (agent.projection.mode_episode.inherited_goal ?? undefined)
                      : undefined)
                  }
                  objective={
                    lastTurn?.goal
                      ? lastTurn.user_messages.find(
                          (message) => message.event_id === lastTurn.turn.root_user_event_id,
                        )?.text
                      : undefined
                  }
                  paused={agent.projection?.mode_episode?.paused === true}
                  running={lastTurn?.turn.state.state === 'running'}
                />
              }
              todo={
                <TodoDock
                  sessionId={selectedSession.id}
                  todo={lastTurn?.todo}
                  running={lastTurn?.turn.state.state === 'running'}
                />
              }
              taskList={lastTurn?.todo}
              summary={
                workspaceId
                  ? {
                      workspaceId,
                      sessionId,
                      running: agent.projection?.active != null,
                      waiting,
                      lastEndedAt: lastTurn?.turn.updated_at,
                      refreshKey: `${lastTurn?.turn.turn_task_id ?? ''}:${lastTurn?.turn.state.state ?? ''}:${lastTurn?.turn.revision ?? ''}`,
                      onOpenReview: () => openRightPanel('review'),
                    }
                  : undefined
              }
              episode={
                agent.projection?.mode_episode ?? {
                  session_id: selectedSession.id,
                  revision: '0',
                  mode: 'normal',
                  paused: false,
                  goal_budget: null,
                  inherited_goal: null,
                }
              }
              onControl={async (action) => {
                const episode = agent.projection?.mode_episode;
                if (!episode) throw new Error('当前模式尚未就绪。');
                const result = await window.aura.v1.controlAgentMode({
                  session_id: selectedSession.id,
                  expected_revision: episode.revision,
                  action,
                });
                agent.refresh();
                // The card says why from the code and Core's text, so they go with the error.
                if (!result.ok)
                  throw Object.assign(new Error(result.error.message), {
                    code: result.error.code,
                    details: result.error.details,
                  });
              }}
            />
          )}

          <div className="conversation-dock" ref={dockRef}>
            <div className="conversation-dock-inner">
              <CoreWaitingNotice />
              {active?.run.state.state === 'awaiting_context_remediation' ? (
                <ContextRemediation
                  key={`${active.run.agent_run_id}:${active.run.revision}`}
                  sessionId={selectedSession.id}
                  runId={active.run.agent_run_id}
                  onChanged={agent.refresh}
                  onOpenModelSettings={onOpenModelSettings}
                  onStop={() => void stop()}
                />
              ) : null}
              {agent.projection ? (
                <FileLinkContext.Provider value={fileLinks}>
                  <InboxPanel
                    inbox={agent.projection.inbox}
                    activeTurn={active?.turn.turn_task_id}
                    onChanged={agent.refresh}
                  />
                </FileLinkContext.Provider>
              ) : null}
              {!demoMode ? (
                <ActivePeerWork
                  key={selectedSession.id}
                  sessionId={selectedSession.id}
                  names={peerNames}
                  inputQueue={agent.projection?.inbox}
                  onChanged={agent.refresh}
                />
              ) : null}
              {active?.pending_query?.state.state === 'pending' ? (
                <QueryForm
                  key={`${active.pending_query.query_id}:${active.pending_query.revision}`}
                  query={active.pending_query}
                  sessionId={selectedSession.id}
                  deadlineAt={active.pending_query_deadline_at}
                  onChanged={agent.refresh}
                />
              ) : null}
              {!demoMode ? (
                <SensitiveInputPanel
                  key={`sensitive:${selectedSession.id}`}
                  sessionId={selectedSession.id}
                />
              ) : null}
              {active?.pending_approval_ids.map((id) => (
                <ApprovalPanel
                  key={id}
                  sessionId={selectedSession.id}
                  approvalId={id}
                  onChanged={agent.refresh}
                />
              ))}
              {!demoMode ? (
                <SubagentApprovals
                  key={`subagents:${selectedSession.id}`}
                  sessionId={selectedSession.id}
                  activeTurn={active?.turn.turn_task_id}
                />
              ) : null}
              {!demoMode ? (
                <SessionApprovalTray
                  // Each keyed sibling states its own identity: two elements in
                  // this list used to carry the bare session id, which is a
                  // duplicate key the moment both render — they always do — and
                  // React then reuses the wrong child's state across updates.
                  key={`approval-tray:${selectedSession.id}`}
                  security={security}
                  sessionId={selectedSession.id}
                />
              ) : null}
              {!demoMode ? (
                <BrowserAssist
                  key={`browser-assist:${selectedSession.id}`}
                  sessionId={selectedSession.id}
                />
              ) : null}
              {!demoMode ? (
                <ChromeSessionStrip
                  key={`chrome:${selectedSession.id}`}
                  sessionId={selectedSession.id}
                />
              ) : null}
              <ResizableComposer
                key={`composer:${selectedSession.id}`}
                lastTurn={continuationHeads(fullTurns ?? []).size > 1 ? undefined : lastTurn}
                sessionId={selectedSession.id}
                activeTurn={active?.turn.turn_task_id}
                latestTurnId={lastTurn?.turn.turn_task_id}
                preparation={{
                  prepare: async () => selectedSession.id,
                  accepted: (id, text) => {
                    if (!selectedSession.title) rememberFirstTitle(id, text);
                  },
                }}
                queuePending={(agent.projection?.inbox.messages.length ?? 0) > 0}
                onChanged={agent.refresh}
                onStop={stop}
                stopping={stopping?.waiting ?? false}
                demoMode={demoMode}
                modelSelector={modelSelector}
                modelSelectorError={selectorError}
                onOpenModelSettings={onOpenModelSettings}
                onOpenPromptInspector={openLatest}
                onOpenSecuritySettings={onOpenSecuritySettings}
                onSetPermissionMode={onSetPermissionMode}
                onSelectModel={selectModel}
                permissionMode={permissionMode}
                permissionTransition={permissionTransition}
                contextUsageSource={latestInspection.source}
                contextUsage={latestInspection.usage}
                compactionRunning={latestInspection.compactionRunning}
                promptInspector={latestInspection.view?.projection}
                workspaceId={workspaceId}
                activeRunId={active?.run.agent_run_id}
                onOpenSettings={onOpenSettings}
                onOpenPanel={openRightPanel}
                fileScope={workspaceId ? fileLinks : undefined}
                conversations={otherConversations(
                  workspaces?.find((workspace) => workspace.id === workspaceId)?.sessions,
                  selectedSession.id,
                )}
              />
            </div>
          </div>
        </div>
        {focusedMember ? (
          <AgentRecord
            key={focusedMember.session_id}
            parentSessionId={selectedSession.id}
            parentTitle={selectedSession.title}
            member={focusedMember}
          />
        ) : null}
      </ConversationAttachments>
    </WorkspaceSplitPane>
  );
}
