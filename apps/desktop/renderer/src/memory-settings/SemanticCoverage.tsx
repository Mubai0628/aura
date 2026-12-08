import { useState } from 'react';
import type { MemoryScope, MemoryVectorCoverage } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { dayTime } from '../ui/dates';
import { Stone } from '../ui/Stone';
import { Ask, Wipe } from '../ui/Wipe';
import { recallFailureText, recallWarming } from './memory-words';

/** Roughly how many segments the local model reads in a second; a note has at least one. */
const LOCAL_RATE = 66;

export function SemanticCoverage({
  scope,
  value,
  error,
  local,
  busy,
  rebuild,
}: {
  scope: MemoryScope;
  value: MemoryVectorCoverage | undefined;
  error: string | undefined;
  /** The local model does the work, at a known pace. */
  local: boolean;
  busy: boolean;
  rebuild: () => Promise<boolean>;
}) {
  const [asking, setAsking] = useState(false);
  const name = scope === 'global' ? '全局记忆' : '项目记忆';
  const left = value ? Math.max(0, value.total - value.covered - value.withheld) : 0;
  // The notes are counted once the model is there; until then the total is not known.
  const uncounted = value?.pending === true && !value.total;
  const pace = local && value ? `，至少 ${Math.ceil(value.total / LOCAL_RATE)} 秒` : '';
  return (
    <div className="memory-cover" role="group" aria-label={`${name}向量`}>
      <Wipe
        over={asking}
        other={
          <Ask
            busy={busy}
            question={
              uncounted ? `重建${name}向量？` : `重建${name} ${value?.total ?? 0} 条向量${pace}？`
            }
            tone="ink"
            yes="确认重建"
            onNo={() => setAsking(false)}
            onYes={() =>
              void rebuild().then((done) => {
                if (done) setAsking(false);
              })
            }
          />
        }
      >
        <div className="memory-cover-line">
          <span>{name}向量</span>
          <span className="memory-cover-bar" data-pending={value?.pending ? '' : undefined}>
            <i style={{ transform: `scaleX(${value?.total ? value.covered / value.total : 0})` }} />
          </span>
          <b
            title={
              value
                ? `待补算 ${left} 条${value.withheld ? `，暂缓 ${value.withheld} 条` : ''}`
                : undefined
            }
          >
            {uncounted ? '待补算' : value ? `${value.covered}/${value.total}` : '…'}
          </b>
          <Stone
            label="重建向量"
            disabled={busy || !(uncounted || value?.total)}
            onClick={() => setAsking(true)}
          >
            <AppIcon name="refresh" />
          </Stone>
        </div>
      </Wipe>
      {error ? <p role="alert">{error}</p> : null}
      {value?.failure && !recallWarming(value.failure.code) ? (
        <p role="status" title={`最近失败 ${dayTime(value.failure.at)}`}>
          {value.withheld ? `${value.withheld} 条暂缓。` : null}
          {recallFailureText(value.failure.code)}
        </p>
      ) : null}
    </div>
  );
}
