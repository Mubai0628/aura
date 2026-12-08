import { useEffect, useState } from 'react';
import type { HookInvocationView } from '@aura/contracts/generated';
import { hookEffectLabel, hookEventLabel, hookOutcomeLabel } from './hook-labels';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { dayTime } from '../ui/dates';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

/** One Hook's recent calls, newest first, read when the user opens them. */
export function HookInvocations({ path, name }: { path: string; name: string }) {
  const [calls, setCalls] = useState<HookInvocationView[]>();
  const [error, setError] = useState<string>();
  const [reload, setReload] = useState(0);
  useEffect(() => {
    let live = true;
    void window.aura.v1.listHookInvocations({ path, turn_task_id: null, limit: 20 }).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setCalls(result.value.invocations);
          setError(undefined);
        } else setError(userMessage(result.error, '调用记录读取失败，请重试。'));
      },
      (reason: unknown) => {
        if (live) setError(userMessage(reason, '调用记录读取失败，请重试。'));
      },
    );
    return () => {
      live = false;
    };
  }, [path, reload]);
  return (
    <section className="hook-invocations" aria-label={`${name} 的最近调用`}>
      <GroupName name="最近调用" count={calls?.length}>
        <Stone label="刷新调用记录" tip="刷新" onClick={() => setReload((value) => value + 1)}>
          <AppIcon name="refresh" />
        </Stone>
      </GroupName>
      {error ? (
        <p role="alert">{error}</p>
      ) : !calls ? (
        <p role="status">正在读取调用记录…</p>
      ) : !calls.length ? (
        <p>还没有调用记录</p>
      ) : (
        <ol>
          {calls.map((call) => {
            const effect = hookEffectLabel(call.effect);
            return (
              <li key={call.invocation_id} data-outcome={call.outcome}>
                <div className="hook-invocation-line">
                  <span>{dayTime(call.started_at)}</span>
                  <span>{hookEventLabel(call.event)}</span>
                  <strong>{hookOutcomeLabel(call.outcome, call.failure)}</strong>
                  <span>{call.duration_ms} 毫秒</span>
                  <span title={`指纹 ${call.fingerprint}`}>{call.hook_version}</span>
                </div>
                {effect ? <p>{effect}</p> : null}
                {call.reason ? <p>原因：{call.reason}</p> : null}
                {call.summary ? <p>变换：{call.summary}</p> : null}
                {call.stderr ? (
                  <details>
                    <summary>标准错误输出</summary>
                    <pre className="code-block">{call.stderr}</pre>
                  </details>
                ) : null}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
