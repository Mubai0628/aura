import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { CheckpointPolicy, CheckpointReport } from '@aura/contracts/generated';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { AppIcon } from '../app-icons';
import {
  loadCheckpoints,
  applyCheckpoints,
  top,
  MIB,
  collectable,
  samePolicy,
} from './checkpoint-format';

type Props = { initial: CheckpointReport; close: () => void; changed: (saved: boolean) => void };
const fields = [
  ['retention_days', '普通记录保留天数', '天', 1, 3650],
  ['recent_tasks', '每会话优先保留', '轮', 1, 10000],
  ['soft_limit_mib', '开始回收', 'MiB', 16, 1048576],
  ['hard_limit_mib', '容量上限', 'MiB', 64, 1048576],
] as const;
type Draft = Record<keyof CheckpointPolicy, string>;

function edit(policy: CheckpointPolicy): Draft {
  return {
    retention_days: String(policy.retention_days),
    recent_tasks: String(policy.recent_tasks),
    soft_limit_mib: String(policy.soft_limit_mib),
    hard_limit_mib: String(policy.hard_limit_mib),
  };
}
function parse(input: Draft) {
  const policy: CheckpointPolicy = {
    retention_days: Number(input.retention_days),
    recent_tasks: Number(input.recent_tasks),
    soft_limit_mib: Number(input.soft_limit_mib),
    hard_limit_mib: Number(input.hard_limit_mib),
  };
  for (const [key, label, , min, max] of fields) {
    if (!Number.isInteger(policy[key]) || policy[key] < min || policy[key] > max)
      return label + '需填写 ' + min + ' 至 ' + max + ' 的整数。';
  }
  if (policy.soft_limit_mib >= policy.hard_limit_mib) return '开始回收的容量应低于容量上限。';
  return policy;
}

export function CheckpointPolicyDialog({ initial, close, changed }: Props) {
  const [draft, setDraft] = useState(() => edit(initial.policy));
  const [baseline, setBaseline] = useState(initial.policy);
  const [preview, setPreview] = useState<{ draft: Draft; data: CheckpointReport }>();
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [conflict, setConflict] = useState<CheckpointPolicy>();
  const [saving, setSaving] = useState(false);
  const flight = useRef(false);
  const firstField = useRef<HTMLInputElement>(null);
  const retryFocus = useRef(false);
  useLayoutEffect(() => {
    // Reloading a conflict removes the focused button. Keep keyboard navigation inside the dialog.
    if (retryFocus.current && !conflict) {
      retryFocus.current = false;
      firstField.current?.focus();
    }
  }, [conflict, retry]);
  const value = parse(draft);
  const dirty = typeof value === 'string' || !samePolicy(value, baseline);
  const ready = preview?.draft === draft ? preview.data : undefined;
  useEffect(() => {
    const next = parse(draft);
    if (typeof next === 'string' || samePolicy(next, baseline)) return;
    let live = true;
    const timer = setTimeout(() => {
      void loadCheckpoints({ ...top, simulate: next })
        .then((data) => {
          if (!live) return;
          if (!samePolicy(baseline, data.policy)) {
            setConflict(data.policy);
            setError('其他窗口已修改策略。请先核对最新值。');
            return;
          }
          setPreview({ draft, data });
        })
        .catch(() => {
          if (live) setError('无法核对策略影响，原设置未更改。请重试。');
        });
    }, 240);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [baseline, draft, retry]);

  async function save() {
    if (!dirty) return true;
    if (flight.current || typeof value === 'string' || !ready || conflict) return false;
    flight.current = true;
    setSaving(true);
    try {
      await applyCheckpoints({
        expected_revision: ready.revision,
        change: { action: 'configure', policy: value },
      });
      setBaseline(value);
      changed(true);
      return true;
    } catch {
      setPreview(undefined);
      setError('无法确认保存结果。请重新核对当前策略和影响范围。');
      return false;
    } finally {
      flight.current = false;
      setSaving(false);
    }
  }
  const pending = dirty && !error && typeof value !== 'string' && !ready;
  const blocked =
    typeof value === 'string' ? value : error || (pending ? '正在核对策略影响。' : undefined);
  return (
    <SmallDialog
      title="保留策略"
      className="checkpoint-policy"
      onClose={close}
      locked={saving}
      editor={{ name: '检查点保留策略', dirty, busy: saving, blocked, save }}
      actions={
        <Stone
          label="保存策略"
          tone="ink"
          side="below"
          disabled={!dirty || !!blocked || saving || !!conflict}
          busy={saving}
          onClick={() =>
            void save().then((ok) => {
              if (ok) close();
            })
          }
        >
          <AppIcon name="check" />
        </Stone>
      }
    >
      <div className="checkpoint-policy-fields">
        {fields.map(([key, label, unit, min, max]) => (
          <label key={key}>
            <span>{label}</span>
            <input
              ref={key === 'retention_days' ? firstField : undefined}
              aria-label={label}
              type="number"
              step={1}
              min={min}
              max={max}
              value={draft[key]}
              disabled={saving || !!conflict}
              onChange={(e) => {
                setError('');
                setDraft({ ...draft, [key]: e.target.value });
              }}
            />
            <span>{unit}</span>
          </label>
        ))}
      </div>
      <p className="checkpoint-note">
        达到回收容量后，从较早的已完成任务开始清理。保留天数到期后，最近的普通记录也会清理。已固定和待恢复的任务受保护。
      </p>
      {typeof value === 'string' ? <p role="alert">{value}</p> : null}
      {pending ? <p role="status">正在核对影响…</p> : null}
      {ready && typeof value !== 'string' ? (
        <div className="checkpoint-impact" role="status">
          <p>按新策略可清理 {collectable(ready)}。保存后会在空闲时分批清理。</p>
          {ready.charged_bytes >= value.hard_limit_mib * MIB ? (
            <p className="is-warning">现有记录已达到新上限，受保护的文件写入将暂停。</p>
          ) : null}
        </div>
      ) : null}
      {error ? (
        <p role="alert">
          {error}{' '}
          <button
            className="text-button"
            type="button"
            onClick={() => {
              retryFocus.current = true;
              setError('');
              setPreview(undefined);
              if (conflict) {
                setBaseline(conflict);
                setDraft(edit(conflict));
                setConflict(undefined);
                changed(false);
              } else setRetry((n) => n + 1);
            }}
          >
            {conflict ? '载入最新值' : '重新核对'}
          </button>
        </p>
      ) : null}
    </SmallDialog>
  );
}
