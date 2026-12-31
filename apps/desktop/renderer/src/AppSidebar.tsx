import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { AppIcon } from './app-icons';
import { WorkspaceIndexBadge } from './files/workspace-indexing';
import {
  readExpandedWorkspaces,
  readSidebarScrollTop,
  rememberExpandedWorkspaces,
  rememberSidebarScrollTop,
} from './sidebar-expansion';
import { saveExpandedWorkspaces, useDesktopUiState } from './desktop-ui-state';
import { WorkspaceActions } from './WorkspaceActions';
import { SessionList } from './SessionList';
import { SidebarItemMenu } from './SidebarItemMenu';
import type { AppScreen, WorkspaceNavigationItem } from './app-shell-types';
import type { NotificationInput } from './notification-center-store';
import { useSessionActivityDetails } from './session-activity';
import { useUnseenSessionDetails } from './unseen-sessions';
import { UpdateDot } from './app-updates/UpdateDot';
import { WorkspaceRelocateButton } from './workspace-relocate/WorkspaceRelocateButton';

interface AppSidebarProps {
  activeScreen: AppScreen;
  demoMode: boolean;
  onNotify: (notice: NotificationInput) => void;
  onOpenSettings: (trigger?: HTMLElement | null) => void;
  onSelectWorkspace: (workspaceId: string) => void;
  onSelectSession: (workspaceId: string, sessionId: string) => void;
  onNewSession: (workspaceId: string) => void;
  selectedSessionId: string;
  selectedWorkspaceId: string;
  workspaces: WorkspaceNavigationItem[];
}

export function AppSidebar({
  activeScreen,
  demoMode,
  onNotify,
  onOpenSettings,
  onSelectWorkspace,
  onSelectSession,
  onNewSession,
  selectedSessionId,
  selectedWorkspaceId,
  workspaces,
}: AppSidebarProps) {
  const activityDetails = useSessionActivityDetails();
  const unseenDetails = useUnseenSessionDetails();
  const uiState = useDesktopUiState();
  const hasSavedExpansion =
    uiState.state.expandedWorkspaces !== null || readExpandedWorkspaces() !== undefined;
  const userToggledRef = useRef(false);
  const diskReconciledRef = useRef(false);
  // What the user left open or closed wins over the selection, including a closed selected one.
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(
    () =>
      new Set(
        uiState.state.expandedWorkspaces ??
          readExpandedWorkspaces() ??
          [selectedWorkspaceId].filter(Boolean),
      ),
  );
  const [previousSelection, setPreviousSelection] = useState(selectedWorkspaceId);
  const pendingWorkspaceExpandSaveRef = useRef<ReadonlySet<string> | undefined>(undefined);
  if (previousSelection !== selectedWorkspaceId) {
    setPreviousSelection(selectedWorkspaceId);
    // Avoid force-expanding the restored startup workspace when a persisted expansion set exists.
    const switchingWorkspaces = previousSelection !== '';
    if (selectedWorkspaceId && (switchingWorkspaces || !hasSavedExpansion)) {
      setExpanded((current) => {
        if (current.has(selectedWorkspaceId)) return current;
        const next = new Set([...current, selectedWorkspaceId]);
        if (userToggledRef.current || uiState.hydrated) {
          pendingWorkspaceExpandSaveRef.current = next;
        }
        return next;
      });
    }
  }
  useEffect(() => {
    const next = pendingWorkspaceExpandSaveRef.current;
    if (!next) return;
    pendingWorkspaceExpandSaveRef.current = undefined;
    saveExpandedWorkspaces(
      workspaces.length > 0
        ? workspaces.map((workspace) => workspace.id).filter((id) => next.has(id))
        : [...next],
    );
  });

  useEffect(() => {
    if (!uiState.hydrated || diskReconciledRef.current) return;
    const savedOnDisk = uiState.state.expandedWorkspaces;
    if (savedOnDisk !== null) {
      diskReconciledRef.current = true;
      rememberExpandedWorkspaces(savedOnDisk);
      if (!userToggledRef.current) {
        setExpanded(new Set(savedOnDisk));
      }
      return;
    }
    const legacy = readExpandedWorkspaces();
    if (legacy !== undefined) {
      diskReconciledRef.current = true;
      saveExpandedWorkspaces(legacy);
      if (!userToggledRef.current) {
        setExpanded(new Set(legacy));
      }
      return;
    }
    if (workspaces.length > 0 && selectedWorkspaceId !== '') {
      diskReconciledRef.current = true;
      const merged = new Set([...expanded, selectedWorkspaceId]);
      const initial = workspaces.map((workspace) => workspace.id).filter((id) => merged.has(id));
      saveExpandedWorkspaces(initial);
    }
  }, [
    uiState.hydrated,
    uiState.state.expandedWorkspaces,
    workspaces,
    expanded,
    selectedWorkspaceId,
  ]);

  const navRef = useRef<HTMLElement>(null);
  const scrollRestoredRef = useRef(false);
  const lastScrollTopRef = useRef<number | undefined>(undefined);
  const pendingRestoreRef = useRef<number | undefined>(undefined);
  useLayoutEffect(() => {
    const nav = navRef.current;
    if (workspaces.length === 0 || scrollRestoredRef.current || !nav) return;
    const saved = readSidebarScrollTop();
    if (saved !== undefined) {
      nav.scrollTop = saved;
      lastScrollTopRef.current = saved;
    }
    if (
      saved !== undefined &&
      saved > 0 &&
      nav.scrollHeight > 0 &&
      nav.scrollHeight - nav.clientHeight < saved - 1
    ) {
      pendingRestoreRef.current = saved;
    } else {
      pendingRestoreRef.current = undefined;
    }
    scrollRestoredRef.current = true;
  }, [workspaces.length]);

  useEffect(() => {
    const nav = navRef.current;
    if (!nav) return;
    let wasHidden = nav.clientWidth === 0 || nav.clientHeight === 0;
    const cancelPending = () => {
      pendingRestoreRef.current = undefined;
    };
    const timer = window.setTimeout(cancelPending, 600);
    nav.addEventListener('wheel', cancelPending, { passive: true });
    nav.addEventListener('pointerdown', cancelPending, { passive: true });
    nav.addEventListener('keydown', cancelPending, { passive: true });
    nav.addEventListener('touchstart', cancelPending, { passive: true });
    const observer =
      typeof ResizeObserver === 'undefined'
        ? undefined
        : new ResizeObserver(() => {
            const isHidden = nav.clientWidth === 0 || nav.clientHeight === 0;
            if (wasHidden && !isHidden && !nav.closest('[inert], [aria-hidden="true"]')) {
              const saved = readSidebarScrollTop();
              if (saved !== undefined) {
                nav.scrollTop = saved;
                lastScrollTopRef.current = saved;
                if (
                  saved > 0 &&
                  nav.scrollHeight > 0 &&
                  nav.scrollHeight - nav.clientHeight < saved - 1
                ) {
                  pendingRestoreRef.current = saved;
                }
              }
            }
            wasHidden = isHidden;
            if (!isHidden && pendingRestoreRef.current !== undefined) {
              const target = pendingRestoreRef.current;
              nav.scrollTop = target;
              lastScrollTopRef.current = target;
              if (nav.scrollTop >= target - 1) {
                pendingRestoreRef.current = undefined;
              }
            }
          });
    observer?.observe(nav);
    return () => {
      window.clearTimeout(timer);
      nav.removeEventListener('wheel', cancelPending);
      nav.removeEventListener('pointerdown', cancelPending);
      nav.removeEventListener('keydown', cancelPending);
      nav.removeEventListener('touchstart', cancelPending);
      observer?.disconnect();
    };
  }, []);

  const pendingToggleSaveRef = useRef<ReadonlySet<string> | undefined>(undefined);
  const toggleWorkspace = (workspaceId: string) => {
    userToggledRef.current = true;
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(workspaceId)) {
        next.delete(workspaceId);
      } else {
        next.add(workspaceId);
      }
      pendingToggleSaveRef.current = next;
      return next;
    });
  };
  useEffect(() => {
    const next = pendingToggleSaveRef.current;
    if (!next) return;
    pendingToggleSaveRef.current = undefined;
    saveExpandedWorkspaces(
      workspaces.length > 0
        ? workspaces.map((workspace) => workspace.id).filter((id) => next.has(id))
        : [...next],
    );
  });

  return (
    <aside aria-label="工作区导航" className="app-sidebar" id="app-sidebar">
      <div className="sidebar-heading">
        <span>工作区</span>
        {demoMode ? (
          <span className="demo-chip">演示</span>
        ) : (
          <WorkspaceActions onCreated={onSelectWorkspace} onNotify={onNotify} />
        )}
      </div>

      <nav
        aria-label="工作区和会话"
        className="workspace-navigation"
        ref={navRef}
        onScroll={(event) => {
          const node = event.currentTarget;
          if (!node.isConnected || workspaces.length === 0 || !scrollRestoredRef.current) return;
          if (node.closest('[inert], [aria-hidden="true"]')) return;
          if (
            node.scrollTop === 0 &&
            node.scrollHeight === 0 &&
            node.clientHeight === 0 &&
            (lastScrollTopRef.current ?? 0) > 0
          ) {
            return;
          }
          if (
            pendingRestoreRef.current !== undefined &&
            node.scrollTop < pendingRestoreRef.current - 1
          ) {
            return;
          }
          lastScrollTopRef.current = node.scrollTop;
          rememberSidebarScrollTop(node.scrollTop);
        }}
      >
        {workspaces.map((workspace) => {
          const isExpanded = expanded.has(workspace.id);
          const isActiveWorkspace = selectedWorkspaceId === workspace.id;
          let workspaceStatus:
            'waiting' | 'running' | 'notice-failed' | 'notice-completed' | undefined;
          let workspaceStatusLabel = '';
          if (!isExpanded) {
            let hasRunning = false;
            let hasFailed = false;
            let hasCompleted = false;
            for (const session of workspace.sessions) {
              const live = activityDetails.get(session.id);
              const notice = unseenDetails.get(session.id);
              if (
                live?.state === 'waiting' ||
                notice === 'approval' ||
                notice === 'question' ||
                notice === 'input'
              ) {
                workspaceStatus = 'waiting';
                workspaceStatusLabel = '等待你处理';
                break;
              }
              if (live?.state === 'running') hasRunning = true;
              else if (notice === 'failed') hasFailed = true;
              else if (notice !== undefined) hasCompleted = true;
            }
            if (!workspaceStatus) {
              if (hasRunning) {
                workspaceStatus = 'running';
                workspaceStatusLabel = '正在运行';
              } else if (hasFailed) {
                workspaceStatus = 'notice-failed';
                workspaceStatusLabel = '任务出错或暂停';
              } else if (hasCompleted) {
                workspaceStatus = 'notice-completed';
                workspaceStatusLabel = '有新通知';
              }
            }
          }

          return (
            <div className="workspace-tree" key={workspace.id}>
              <div
                className={[
                  'workspace-row',
                  isActiveWorkspace && 'is-active',
                  workspace.offline && 'is-offline',
                ]
                  .filter(Boolean)
                  .join(' ')}
                data-workspace-status={workspaceStatus}
              >
                <button
                  aria-expanded={isExpanded}
                  aria-label={`${isExpanded ? '收起' : '展开'} ${workspace.name}`}
                  className="tree-toggle"
                  onClick={() => toggleWorkspace(workspace.id)}
                  type="button"
                >
                  <AppIcon name="chevron-right" size={14} />
                </button>
                <button
                  className="workspace-select"
                  onClick={() => onSelectWorkspace(workspace.id)}
                  title={workspace.root}
                  type="button"
                >
                  <AppIcon name="workspace" />
                  <span>{workspace.name}</span>
                  {workspaceStatus ? (
                    <span
                      className={`workspace-notice is-${workspaceStatus}`}
                      role="img"
                      aria-label={workspaceStatusLabel}
                      title={workspaceStatusLabel}
                    />
                  ) : null}
                  {demoMode ? null : <WorkspaceIndexBadge workspaceId={workspace.id} />}
                </button>
                {workspace.offline && !demoMode ? (
                  <WorkspaceRelocateButton workspace={workspace} onNotify={onNotify} />
                ) : null}
                <SidebarItemMenu workspace={workspace} onNotify={onNotify} />
                <button
                  aria-label={`在 ${workspace.name} 新建会话`}
                  title="新建会话"
                  className="icon-button workspace-new-session"
                  type="button"
                  onClick={() => onNewSession(workspace.id)}
                >
                  <AppIcon name="plus" size={16} />
                </button>
              </div>

              {isExpanded ? (
                <SessionList
                  activeScreen={activeScreen}
                  activityDetails={activityDetails}
                  onSelectSession={onSelectSession}
                  selectedSessionId={selectedSessionId}
                  unseenDetails={unseenDetails}
                  workspace={workspace}
                />
              ) : null}
            </div>
          );
        })}
      </nav>

      <div className="sidebar-footer">
        <button
          aria-current={activeScreen === 'settings' ? 'page' : undefined}
          className={activeScreen === 'settings' ? 'settings-link is-active' : 'settings-link'}
          onClick={(event) => onOpenSettings(event.currentTarget)}
          type="button"
        >
          <AppIcon name="settings" />
          <span>设置</span>
          <UpdateDot />
        </button>
      </div>
    </aside>
  );
}
