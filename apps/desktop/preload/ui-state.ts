import { ipcRenderer } from 'electron';
import {
  DESKTOP_UI_STATE_CHANNEL,
  isDesktopUiStateCommand,
  readDesktopUiState,
  type DesktopUiStateApiV1,
  type DesktopUiStateCommand,
  type DesktopUiStateV1,
} from '../shared/ui-state.js';

async function invoke(command: DesktopUiStateCommand): Promise<DesktopUiStateV1> {
  if (!isDesktopUiStateCommand(command)) {
    throw new Error('Invalid desktop UI state command.');
  }
  const value: unknown = await ipcRenderer.invoke(DESKTOP_UI_STATE_CHANNEL, command);
  return readDesktopUiState(value);
}

/** Whitelisted bridge for `<dataRoot>/desktop/ui-state.v1.json`. */
export function uiStateBridge(): DesktopUiStateApiV1 {
  return {
    read: () => invoke({ kind: 'get' }),
    setExpandedWorkspaces: (workspaceIds) =>
      invoke({ kind: 'set-expanded-workspaces', workspaceIds: [...workspaceIds] }),
    setTurnDisclosure: (sessionId, turnTaskId, disclosure) =>
      invoke({ kind: 'set-turn-disclosure', sessionId, turnTaskId, disclosure }),
    pruneSessionTurns: (sessionId, keepTurnTaskIds) =>
      invoke({ kind: 'prune-session-turns', sessionId, keepTurnTaskIds: [...keepTurnTaskIds] }),
  };
}
