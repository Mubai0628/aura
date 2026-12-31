import { useEffect, useState, type ReactNode } from 'react';
import type {
  AgentChangeEntry,
  AgentChangePreview,
  AgentInterruptedCommand,
  AgentLiveOperation,
  ContentHash,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { toolTabs } from '../right-workspace/tool-tabs';
import { ShellExecutionDetails } from '../ShellExecutionDetails';
import { dayTime } from '../ui/dates';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import './interruption-review.css';

type Props = {
  sessionId: string;
  preview: AgentChangePreview | undefined;
  reading: boolean;
  busy: boolean;
  error: string | undefined;
  onRefresh: () => void;
  onPoll?: () => void;
  onClose: () => void;
  onFiles: (path?: string) => void;
  onConfirm: (revision?: ContentHash) => Promise<void>;
  children: ReactNode;
};

const FILE_STATE: Record<AgentChangeEntry['kind'], string> = {
  created: '已新建',
  changed: '已修改',
  deleted: '已删除',
  conflict: '与记录不同',
  restored: '已回退',
  interrupted: '写入待核对',
};

const PROCESS_STATE: Record<AgentInterruptedCommand['process_state'], string> = {
  ended: '进程已结束',
  running: '进程仍在运行',
  unverified: '无法确认进程状态',
};

const OPERATION_STATE: Record<string, string> = {
  prepared: '待执行',
  running: '执行中',
  waiting_external: '等待外部响应',
  cancel_requested: '停止中',
};

function shortId(id: string) {
  return id.length > 16 ? `${id.slice(0, 12)}…` : id;
}

function Command({
  sessionId,
  command,
  onOpenProcesses,
  onPoll,
}: {
  sessionId: string;
  command: AgentInterruptedCommand;
  onOpenProcesses: () => void;
  onPoll: () => void;
}) {
  const [showOutput, setShowOutput] = useState(false);
  const [copied, setCopied] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [stopError, setStopError] = useState<string>();
  const shell = command.shell === 'powershell' ? 'PowerShell' : '命令提示符';
  const live = command.process_state !== 'ended';
  const killCommand = `Stop-Process -Id ${command.process_id} -Force`;

  async function stopProcess() {
    if (stopping) return;
    setStopping(true);
    setStopError(undefined);
    try {
      const api = window.aura.v1.terminal;
      if (!api?.stopProcess) {
        setStopError('当前环境不支持直接停止进程，可复制终止命令手动结束或刷新状态。');
        onPoll();
        return;
      }
      const result = await api.stopProcess({
        session_id: sessionId,
        tool_call_id: command.tool_call_id,
      });
      if (!result.ok || !result.value.stopped) {
        setStopError('未能确认进程已停止，可复制终止命令手动结束或刷新状态。');
      }
      onPoll();
    } catch {
      setStopError('未能确认进程已停止，可复制终止命令手动结束或刷新状态。');
      onPoll();
    } finally {
      setStopping(false);
    }
  }

  async function copyKillCommand() {
    try {
      await navigator.clipboard?.writeText(killCommand);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section className="interruption-command">
      <header>
        <AppIcon name="terminal" />
        <strong>{shell}</strong>
        <span className="interruption-pid">PID {command.process_id}</span>
        {command.process_name ? (
          <span className="interruption-process-name">{command.process_name}</span>
        ) : null}
        <span data-state={command.process_state}>{PROCESS_STATE[command.process_state]}</span>
      </header>
      {command.started_at || command.working_dir || command.operation_id ? (
        <div className="interruption-meta">
          {command.started_at ? <span>启动 {dayTime(command.started_at)}</span> : null}
          {command.working_dir ? (
            <span title={command.working_dir}>目录 {command.working_dir}</span>
          ) : null}
          {command.operation_id ? (
            <span title={command.operation_id}>操作 {shortId(command.operation_id)}</span>
          ) : null}
        </div>
      ) : null}
      <pre className="code-block" tabIndex={0} aria-label={shell + ' 原命令'}>
        {command.script}
      </pre>
      <div className="interruption-command-actions">
        {live ? (
          <button
            type="button"
            className="button is-danger-ghost"
            disabled={stopping}
            aria-busy={stopping}
            onClick={() => void stopProcess()}
          >
            {stopping ? '正在停止…' : '停止进程'}
          </button>
        ) : null}
        <button
          type="button"
          className="button is-ghost"
          aria-expanded={showOutput}
          onClick={() => setShowOutput((value) => !value)}
        >
          {showOutput ? '收起输出' : '查看执行输出'}
        </button>
        <button type="button" className="button is-ghost" onClick={onOpenProcesses}>
          打开进程面板
        </button>
        {live && command.process_id > 0 ? (
          <button
            type="button"
            className="button is-ghost"
            title={killCommand}
            onClick={() => void copyKillCommand()}
          >
            {copied ? '已复制' : '复制终止命令'}
          </button>
        ) : null}
      </div>
      {stopError ? (
        <p className="interruption-stop-error" role="alert">
          {stopError}
        </p>
      ) : null}
      {showOutput ? (
        <div className="interruption-output">
          <ShellExecutionDetails
            sessionId={sessionId}
            callId={command.tool_call_id}
            onClose={() => setShowOutput(false)}
          />
        </div>
      ) : null}
    </section>
  );
}

function LiveOperations({ operations }: { operations: AgentLiveOperation[] }) {
  return (
    <section className="interruption-live-ops" aria-label="正在进行的操作">
      <h3>正在进行的操作</h3>
      <ul>
        {operations.map((op) => (
          <li key={op.operation_id}>
            <div className="interruption-live-head">
              <AppIcon name="activity" size={14} />
              <code>{op.kind}</code>
              <span data-state="running">{OPERATION_STATE[op.state] ?? op.state}</span>
            </div>
            {op.summary ? <p className="interruption-live-summary">{op.summary}</p> : null}
            <div className="interruption-meta">
              {op.started_at ? <span>开始 {dayTime(op.started_at)}</span> : null}
              <span title={op.operation_id}>操作 {shortId(op.operation_id)}</span>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Files({
  entries,
  onFiles,
  busy,
}: { entries: AgentChangeEntry[] } & Pick<Props, 'onFiles' | 'busy'>) {
  return (
    <section className="interruption-files">
      <h3>当前文件</h3>
      <ul>
        {entries.map((entry) => (
          <li key={entry.path}>
            <button
              type="button"
              aria-label={'查看 ' + entry.path + ' 的改动'}
              onClick={() => onFiles(entry.path)}
              disabled={busy}
            >
              <AppIcon name="file" size={14} />
              <code>
                <bdi>{entry.path}</bdi>
              </code>
              <span data-attention={entry.kind === 'conflict' || entry.kind === 'interrupted'}>
                {entry.keeps_edits ? '含后续修改' : FILE_STATE[entry.kind]}
              </span>
              <AppIcon name="chevron-right" size={12} />
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Displays running processes/operations blocking direct continuation and lets the user inspect or stop them. */
export function InterruptionReview({
  sessionId,
  preview,
  reading,
  busy,
  error,
  onRefresh,
  onPoll,
  onClose,
  onFiles,
  onConfirm,
  children,
}: Props) {
  const info = preview?.review?.interruption;
  const commands = info?.commands ?? [];
  const activeOps = info?.active_operations ?? [];
  const commandsStopped = commands.every((row) => row.process_state === 'ended');
  const allStopped = (!!preview && !info) || (!!info && commandsStopped && activeOps.length === 0);
  const canContinue = !error && !reading && allStopped;
  const retry = !canContinue && !reading;
  const poll = onPoll ?? onRefresh;

  useEffect(() => {
    if (reading || busy || error || !info || allStopped) return;
    const timer = window.setInterval(poll, 3000);
    return () => window.clearInterval(timer);
  }, [reading, busy, error, info, allStopped, poll]);

  return (
    <SmallDialog
      title="查看运行中的操作"
      className="interruption-review"
      locked={busy}
      onClose={onClose}
      actions={
        !retry ? (
          <Stone label="刷新状态" side="below" disabled={busy || reading} onClick={onRefresh}>
            <AppIcon name="refresh" />
          </Stone>
        ) : undefined
      }
    >
      <div className="interruption-content" role="region" aria-label="中断现场" tabIndex={0}>
        {reading && !preview ? <p role="status">正在读取进程和操作状态…</p> : null}
        {children}
        {info ? (
          <>
            <p className="interruption-status">
              <AppIcon name="warning" />
              {allStopped
                ? '相关进程和操作均已结束。继续将保留当前文件，不会重跑以下命令。'
                : '仍有进程或操作未结束，或无法确认进程状态；可尝试停止或等待结束后再继续。'}
            </p>
            {commands.map((command) => (
              <Command
                key={command.tool_call_id}
                sessionId={sessionId}
                command={command}
                onPoll={poll}
                onOpenProcesses={() => {
                  toolTabs.reveal(sessionId, 'process');
                  onClose();
                }}
              />
            ))}
            {activeOps.length > 0 ? <LiveOperations operations={activeOps} /> : null}
          </>
        ) : !reading && !error && preview ? (
          <p className="interruption-status">
            <AppIcon name="warning" />
            相关进程和操作均已结束，可以按当前进度继续。
          </p>
        ) : !reading && !error ? (
          <p role="status">操作记录已变化，暂时无法继续。请刷新状态。</p>
        ) : null}
        {preview?.entries.length ? (
          <Files entries={preview.entries} onFiles={onFiles} busy={busy} />
        ) : null}
      </div>
      {error ? <p role="alert">{error}</p> : null}
      <footer>
        {preview && !reading ? (
          <button
            type="button"
            className="button is-ghost"
            onClick={() => onFiles()}
            disabled={busy}
          >
            查看改动
          </button>
        ) : null}
        <button type="button" className="button" disabled={busy} onClick={onClose}>
          取消
        </button>
        {canContinue ? (
          <button
            type="button"
            className="button is-primary"
            aria-busy={busy}
            disabled={busy}
            onClick={() => void onConfirm(info?.revision ?? undefined)}
          >
            按当前进度继续
          </button>
        ) : retry ? (
          <button type="button" className="button is-primary" disabled={busy} onClick={onRefresh}>
            <AppIcon name="refresh" size={14} />
            刷新状态
          </button>
        ) : null}
      </footer>
    </SmallDialog>
  );
}
