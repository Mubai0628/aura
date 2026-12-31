import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { DesktopUiStateApiV1, DesktopUiStateV1 } from '../../shared/ui-state';
import { AppSidebar } from './AppSidebar';
import type { WorkspaceNavigationItem } from './app-shell-types';
import { resetDesktopUiStateForTests } from './desktop-ui-state';
import { SIDEBAR_EXPANDED_KEY } from './sidebar-expansion';

const workspaces: WorkspaceNavigationItem[] = [
  {
    id: 'ws_1',
    name: 'Alpha',
    root: 'D:\\Alpha',
    offline: false,
    sessions: [{ id: 'ses_1', title: 'Alpha Chat', state: 'idle' }],
  },
  {
    id: 'ws_2',
    name: 'Beta',
    root: 'D:\\Beta',
    offline: false,
    sessions: [{ id: 'ses_2', title: 'Beta Chat', state: 'idle' }],
  },
];

function createDiskMock(initial: DesktopUiStateV1): {
  api: DesktopUiStateApiV1;
  state: DesktopUiStateV1;
} {
  const state: DesktopUiStateV1 = {
    expandedWorkspaces: initial.expandedWorkspaces ? [...initial.expandedWorkspaces] : null,
    recentTurnDisclosures: structuredClone(initial.recentTurnDisclosures),
  };
  const api: DesktopUiStateApiV1 = {
    read: vi.fn(async () => structuredClone(state)),
    setExpandedWorkspaces: vi.fn(async (ids) => {
      state.expandedWorkspaces = [...ids];
      return structuredClone(state);
    }),
    setTurnDisclosure: vi.fn(async (sessionId, turnTaskId, disclosure) => {
      state.recentTurnDisclosures[sessionId] = {
        ...(state.recentTurnDisclosures[sessionId] ?? {}),
        [turnTaskId]: disclosure,
      };
      return structuredClone(state);
    }),
    pruneSessionTurns: vi.fn(async (sessionId, keepIds) => {
      const existing = state.recentTurnDisclosures[sessionId];
      if (existing) {
        const keep = new Set(keepIds);
        for (const key of Object.keys(existing)) {
          if (!keep.has(key)) delete existing[key];
        }
      }
      return structuredClone(state);
    }),
  };
  return { api, state };
}

function mountSidebar(selectedWorkspaceId: string) {
  return render(
    <AppSidebar
      activeScreen="workspace"
      demoMode={false}
      onNotify={vi.fn()}
      onOpenSettings={vi.fn()}
      onSelectWorkspace={vi.fn()}
      onSelectSession={vi.fn()}
      onNewSession={vi.fn()}
      selectedSessionId={selectedWorkspaceId === 'ws_1' ? 'ses_1' : ''}
      selectedWorkspaceId={selectedWorkspaceId}
      workspaces={workspaces}
    />,
  );
}

beforeEach(() => {
  localStorage.clear();
  resetDesktopUiStateForTests();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopUiStateForTests();
  Reflect.deleteProperty(window, 'aura');
});

test('disk state restores exact workspace expansion including collapsed selected workspace', async () => {
  // Even if localStorage is stale or empty, disk state wins across restart/upgrade.
  localStorage.setItem(SIDEBAR_EXPANDED_KEY, JSON.stringify(['ws_1', 'ws_2']));
  const disk = createDiskMock({ expandedWorkspaces: ['ws_2'], recentTurnDisclosures: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { uiState: disk.api } },
  });

  const view = mountSidebar('');
  await act(async () => {
    await Promise.resolve();
  });

  // Hydrating selectedWorkspaceId from '' -> 'ws_1' must NOT force-expand collapsed ws_1.
  view.rerender(
    <AppSidebar
      activeScreen="workspace"
      demoMode={false}
      onNotify={vi.fn()}
      onOpenSettings={vi.fn()}
      onSelectWorkspace={vi.fn()}
      onSelectSession={vi.fn()}
      onNewSession={vi.fn()}
      selectedSessionId="ses_1"
      selectedWorkspaceId="ws_1"
      workspaces={workspaces}
    />,
  );

  expect(screen.getByRole('button', { name: '展开 Alpha' }).getAttribute('aria-expanded')).toBe(
    'false',
  );
  expect(screen.getByRole('button', { name: '收起 Beta' }).getAttribute('aria-expanded')).toBe(
    'true',
  );
});

test('toggling workspaces persists empty all-collapsed state across simulated restart', async () => {
  const disk = createDiskMock({ expandedWorkspaces: ['ws_1'], recentTurnDisclosures: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { uiState: disk.api } },
  });

  const first = mountSidebar('ws_1');
  await act(async () => {
    await Promise.resolve();
  });
  fireEvent.click(screen.getByRole('button', { name: '收起 Alpha' }));
  expect(disk.state.expandedWorkspaces).toEqual([]);
  first.unmount();

  // Simulate app restart with cleared localStorage and fresh store cache.
  localStorage.clear();
  resetDesktopUiStateForTests();
  mountSidebar('ws_1');
  await act(async () => {
    await Promise.resolve();
  });

  expect(screen.getByRole('button', { name: '展开 Alpha' }).getAttribute('aria-expanded')).toBe(
    'false',
  );
  expect(screen.getByRole('button', { name: '展开 Beta' }).getAttribute('aria-expanded')).toBe(
    'false',
  );
});

test('migrates legacy localStorage expansion to disk when disk state has never been written', async () => {
  localStorage.setItem(SIDEBAR_EXPANDED_KEY, JSON.stringify(['ws_2']));
  const disk = createDiskMock({ expandedWorkspaces: null, recentTurnDisclosures: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { uiState: disk.api } },
  });

  mountSidebar('ws_1');
  await act(async () => {
    await Promise.resolve();
  });

  expect(disk.state.expandedWorkspaces).toEqual(['ws_2']);
  expect(screen.getByRole('button', { name: '收起 Beta' }).getAttribute('aria-expanded')).toBe(
    'true',
  );
  expect(screen.getByRole('button', { name: '展开 Alpha' }).getAttribute('aria-expanded')).toBe(
    'false',
  );
});
