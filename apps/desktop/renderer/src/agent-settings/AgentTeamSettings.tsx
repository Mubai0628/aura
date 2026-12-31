import type {
  AgentTeamLimits,
  AgentTeamPermissions,
  AgentTeamSettingsView,
} from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import { userMessage } from '../agent-session/user-message';
import { PageAlert, SettingsPage, Tiles } from '../ui/SettingsPage';
import { PeerTile } from './PeerTile';
import { TeamLimitsTile } from './TeamLimitsTile';
import { TeamPermissionsTile } from './TeamPermissionsTile';

const UNREADABLE = '读不到多 Agent 的设置，请重试。';
const NOT_SAVED = '多 Agent 的设置没有保存，请重试。';
const UNCONFIRMED = '保存结果尚未确认，请先重新读取核对，不要重复保存。';
type Read = { view: AgentTeamSettingsView } | { problem: string };
const readSettings = async (): Promise<Read> => {
  try {
    const result = await window.aura.v1.readAgentTeamSettings();
    return result.ok ? { view: result.value } : { problem: userMessage(result.error, UNREADABLE) };
  } catch {
    return { problem: UNREADABLE };
  }
};

/**
 * 设置 → 多 Agent: how many sub-agents run and how far each may go, what they may do, and what
 * sessions may hand each other. Each change is saved at once.
 */
export function AgentTeamSettings({ coreReady }: { coreReady: boolean }) {
  const [view, setView] = useState<AgentTeamSettingsView>();
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [uncertain, setUncertain] = useState(false);
  const show = (read: Read) => {
    if ('view' in read) {
      setView(read.view);
      setProblem(undefined);
      setUncertain(false);
    } else setProblem(read.problem);
  };
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void readSettings().then((read) => {
      if (live) show(read);
    });
    return () => {
      live = false;
    };
  }, [coreReady]);
  const save = async (change: {
    limits?: AgentTeamLimits;
    permissions?: AgentTeamPermissions;
  }): Promise<boolean> => {
    if (busyRef.current || view === undefined || busy || uncertain || !coreReady) return false;
    busyRef.current = true;
    setBusy(true);
    try {
      const result = await window.aura.v1.setAgentTeamSettings({
        limits: view.limits,
        ...change,
        expected_revision: view.revision,
      });
      if (result.ok) {
        show({ view: result.value });
        return true;
      }
      // Changed elsewhere: the page shows what is saved now, and still says why this did not go in.
      if (result.error.message.includes('agents.limits_changed')) show(await readSettings());
      setProblem(userMessage(result.error, NOT_SAVED));
      return false;
    } catch {
      setProblem(UNCONFIRMED);
      setUncertain(true);
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };
  const disabled = !coreReady || view === undefined || busy || uncertain;
  return (
    <SettingsPage title="多 Agent">
      {coreReady ? null : (
        <p className="page-note" role="status">
          Aura Core 还没有就绪，现在不能修改。
        </p>
      )}
      <Tiles
        left={
          <TeamLimitsTile disabled={disabled} view={view} onSave={(limits) => save({ limits })} />
        }
        right={
          <TeamPermissionsTile
            defaults={view?.permission_defaults}
            disabled={disabled}
            permissions={view?.permissions}
            onSave={(permissions) => void save({ permissions })}
          />
        }
        third={<PeerTile coreReady={coreReady} />}
      />
      {problem ? (
        <PageAlert>
          {problem}
          {view === undefined || uncertain ? (
            <button
              className="button"
              disabled={busy}
              type="button"
              onClick={() => void readSettings().then(show)}
            >
              重新读取
            </button>
          ) : null}
        </PageAlert>
      ) : null}
    </SettingsPage>
  );
}
