import type { ManagedProcessViewV1 } from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import { AppIcon } from '../app-icons';
import { PaneBar } from '../right-workspace/Pane';
import { ShellExecutionDetails } from '../ShellExecutionDetails';
import { ToolIcon } from '../tool-icon';
import { clock, dayTime } from '../ui/dates';
import { Stone } from '../ui/Stone';
import { terminalApi } from './store';
import './process-panel.css';
import { processListFailure, processStopFailure } from './failure-words';
/** A stop Core answered without confirming the program ended. */
const STOP_UNCONFIRMED = '停止尚未确认，进程可能仍在运行；点“刷新”查看，仍在运行就再停一次。';

export function ProcessPanel({
  sessionId,
  onViewTerminal,
}: {
  sessionId?: string | undefined;
  onViewTerminal: (id: string) => void;
}) {
  return sessionId ? (
    <Processes key={sessionId} sessionId={sessionId} onViewTerminal={onViewTerminal} />
  ) : (
    <p className="pane-none">请先选择会话</p>
  );
}
function Processes({
  sessionId,
  onViewTerminal,
}: {
  sessionId: string;
  onViewTerminal: (id: string) => void;
}) {
  const [processes, setProcesses] = useState<ManagedProcessViewV1[]>([]);
  const [error, setError] = useState('');
  const [stopError, setStopError] = useState('');
  const [selected, setSelected] = useState('');
  const [busy, setBusy] = useState('');
  const refresh = useRef<() => Promise<void>>(async () => {});
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    let pending = false;
    refresh.current = async () => {
      if (pending) return;
      pending = true;
      try {
        const result = await terminalApi()?.listProcesses({ session_id: sessionId });
        if (alive.current && result) {
          if (result.ok) {
            setProcesses(result.value.processes);
            setError('');
          } else setError(processListFailure(result.error));
        }
      } catch (reason) {
        if (alive.current) setError(processListFailure(reason));
      } finally {
        pending = false;
      }
    };
    void refresh.current();
    const timer = window.setInterval(() => void refresh.current(), 1000);
    return () => {
      alive.current = false;
      window.clearInterval(timer);
    };
  }, [sessionId]);
  const stop = async (toolCallId: string) => {
    setStopError('');
    setBusy(toolCallId);
    try {
      const result = await terminalApi()?.stopProcess({
        session_id: sessionId,
        tool_call_id: toolCallId,
      });
      if (alive.current && result && (!result.ok || !result.value.stopped))
        setStopError(result.ok ? STOP_UNCONFIRMED : processStopFailure(result.error));
    } catch {
      if (alive.current) setStopError(STOP_UNCONFIRMED);
    } finally {
      if (alive.current) {
        setBusy('');
        void refresh.current();
      }
    }
  };
  return (
    <section className="process-panel" aria-label="会话后台进程">
      <PaneBar count={processes.length || undefined} name="后台进程">
        <Stone label="刷新" side="below" onClick={() => void refresh.current()}>
          <AppIcon name="refresh" />
        </Stone>
      </PaneBar>
      {error ? <p role="alert">{error}</p> : null}
      {stopError ? <p role="alert">{stopError}</p> : null}
      {processes.length ? (
        <ul>
          {processes.map((process) => {
            const agent = process.kind === 'terminal';
            return (
              <li
                aria-label={agent ? 'Agent 终端' : 'Shell 后台进程'}
                className="pane-row"
                key={process.tool_call_id}
              >
                <AppIcon name={agent ? 'model' : 'terminal'} />
                <code title={process.command}>{process.command}</code>
                <time dateTime={process.started_at} title={`开始于 ${dayTime(process.started_at)}`}>
                  {clock(process.started_at)}
                </time>
                <Stone
                  label={process.terminal_id ? '查看终端' : '查看输出'}
                  onClick={() =>
                    process.terminal_id
                      ? onViewTerminal(process.terminal_id)
                      : setSelected(process.tool_call_id)
                  }
                >
                  <AppIcon name="eye" />
                </Stone>
                <Stone
                  busy={busy === process.tool_call_id}
                  disabled={!!busy}
                  label="停止"
                  tone="danger"
                  onClick={() => void stop(process.tool_call_id)}
                >
                  <ToolIcon name="circle-slash" size={16} />
                </Stone>
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="pane-none">没有后台进程</p>
      )}
      {selected ? (
        <ShellExecutionDetails
          callId={selected}
          sessionId={sessionId}
          onClose={() => setSelected('')}
        />
      ) : null}
    </section>
  );
}
