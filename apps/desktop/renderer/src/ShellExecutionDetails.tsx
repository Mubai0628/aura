import type { ShellExecutionView } from '@aura/contracts/generated';
import { useCallback, useEffect, useRef, useState } from 'react';
import { failedAction } from './agent-session/failure-text';
import { AppIcon } from './app-icons';
import { plainPath } from './plain-path';
import { PaneBar } from './right-workspace/Pane';
import { processStopFailure } from './terminal/failure-words';
import { ToolIcon } from './tool-icon';
import { dayTime } from './ui/dates';
import { Facts } from './ui/Mark';
import { Stone } from './ui/Stone';
import './terminal/process-panel.css';

const labels: Record<ShellExecutionView['state'], string> = {
  waiting: '未完成 · 等待执行',
  running: '未完成 · 直接执行中',
  completed: '调用已完成',
  failed: '工具调用失败',
  interrupted: '已中断 · 未正常完成',
  indeterminate: '直接执行状态暂不确定',
};
const backgroundLabels = {
  running: '仍在运行',
  exited: '已退出',
  interrupted: '已停止',
  unknown: '状态暂不确定',
};

export function ShellExecutionDetails({
  sessionId,
  callId,
  onClose,
}: {
  sessionId: string;
  callId: string;
  onClose?: (() => void) | undefined;
}) {
  return (
    <ShellExecutionRecord
      callId={callId}
      key={`${sessionId}:${callId}`}
      sessionId={sessionId}
      onClose={onClose}
    />
  );
}

function ShellExecutionRecord({
  sessionId,
  callId,
  onClose,
}: {
  sessionId: string;
  callId: string;
  onClose: (() => void) | undefined;
}) {
  const [view, setView] = useState<ShellExecutionView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const current = useRef<ShellExecutionView | null>(null);
  const pending = useRef(false);
  const alive = useRef(true);
  const query = useCallback(async () => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    try {
      const previous = current.current;
      const result = await window.aura.v1.readShellExecution({
        session_id: sessionId,
        input: {
          tool_call_id: callId,
          stdout_offset: previous?.stdout.length ?? 0,
          stderr_offset: previous?.stderr.length ?? 0,
          max_bytes: 16384,
        },
      });
      if (!alive.current) return;
      if (!result.ok) {
        setError(failedAction(result.error, '命令输出读不出来', '点“刷新状态”再读一次。'));
        return;
      }
      const next = {
        ...result.value,
        stdout: [...(previous?.stdout ?? []), ...result.value.stdout],
        stderr: [...(previous?.stderr ?? []), ...result.value.stderr],
      };
      current.current = next;
      setView(next);
      setError(null);
    } catch (reason) {
      if (alive.current)
        setError(failedAction(reason, '命令输出读不出来', '点“刷新状态”再读一次。'));
    } finally {
      pending.current = false;
      if (alive.current) setBusy(false);
    }
  }, [sessionId, callId]);
  useEffect(() => {
    alive.current = true;
    void query();
    const timer = window.setInterval(() => {
      const value = current.current;
      if (
        value?.state === 'running' ||
        value?.state === 'waiting' ||
        value?.background === 'running'
      )
        void query();
    }, 3000);
    return () => {
      alive.current = false;
      window.clearInterval(timer);
    };
  }, [query]);
  async function stop() {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    try {
      const result = await window.aura.v1.stopShellExecution({
        session_id: sessionId,
        input: { tool_call_id: callId },
      });
      if (alive.current && !result.ok) setError(processStopFailure(result.error, '刷新状态'));
    } catch (reason) {
      if (alive.current) setError(processStopFailure(reason, '刷新状态'));
    } finally {
      pending.current = false;
      if (alive.current) {
        setBusy(false);
        void query();
      }
    }
  }
  const decode = (bytes: number[]) => new TextDecoder().decode(new Uint8Array(bytes));
  return (
    <section className="shell-record" aria-label="Shell 执行记录">
      <PaneBar
        name={
          view
            ? `${labels[view.state]}${
                view.exit_code !== null && view.exit_code !== undefined
                  ? ` · 退出码 ${view.exit_code}`
                  : ''
              }`
            : '正在读取执行记录…'
        }
      >
        <Stone busy={busy} disabled={busy} label="刷新状态" onClick={() => void query()}>
          <AppIcon name="refresh" />
        </Stone>
        {view?.state === 'running' || view?.background === 'running' ? (
          <Stone
            disabled={busy}
            label="停止本次托管进程"
            tip="停止"
            tone="danger"
            onClick={() => void stop()}
          >
            <ToolIcon name="circle-slash" size={16} />
          </Stone>
        ) : null}
        {onClose ? (
          <Stone label="关闭输出记录" tip="关闭" onClick={onClose}>
            <AppIcon name="close" />
          </Stone>
        ) : null}
      </PaneBar>
      {error ? <p role="alert">{error}</p> : null}
      {view ? (
        <>
          {view.diagnostic ? <p>{view.diagnostic}</p> : null}
          <Facts
            facts={[
              [
                '后台进程',
                view.background
                  ? `${backgroundLabels[view.background]}，任务结束后可继续运行，退出 Aura 时停止`
                  : undefined,
              ],
              ['工作目录', <code key="folder">{plainPath(view.command.working_directory)}</code>],
              ['环境', `${view.command.shell} · ${view.environment_version}`],
              ['开始', view.started_at ? dayTime(view.started_at) : '没有启动记录'],
              ['结束', view.finished_at ? dayTime(view.finished_at) : '没有结束记录'],
            ]}
          />
          <details>
            <summary>原始命令与输入</summary>
            <pre>{JSON.stringify(view.original_input, null, 2)}</pre>
          </details>
          {view.submitted_script ? (
            <details>
              <summary>实际提交的脚本</summary>
              <pre>{view.submitted_script}</pre>
            </details>
          ) : null}
          <h4>标准输出</h4>
          <pre>{decode(view.stdout) || '（无输出）'}</pre>
          <h4>标准错误</h4>
          <pre>{decode(view.stderr) || '（无输出）'}</pre>
          {view.output_truncated ? <p>输出达到保留上限，超出部分未保存</p> : null}
          {view.stdout_next || view.stderr_next ? (
            <button
              className="button is-small"
              disabled={busy}
              type="button"
              onClick={() => void query()}
            >
              读取更多输出
            </button>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
