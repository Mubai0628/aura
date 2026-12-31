import { memo } from 'react';
import type { AgentAttemptMeter } from '@aura/contracts/generated';
import './attempt-meter.css';

type Usage = Pick<
  AgentAttemptMeter,
  | 'sent'
  | 'metered'
  | 'input_tokens'
  | 'output_tokens'
  | 'cached_input_tokens'
  | 'completed_operations'
  | 'uncertain_operations'
>;

function sum(rows: Usage[]): Usage {
  const total = {
    sent: 0,
    metered: 0,
    input_tokens: 0,
    output_tokens: 0,
    cached_input_tokens: 0,
    completed_operations: 0,
    uncertain_operations: 0,
  };
  for (const row of rows) {
    total.sent += row.sent;
    total.metered += row.metered;
    total.input_tokens += row.input_tokens;
    total.output_tokens += row.output_tokens;
    total.cached_input_tokens += row.cached_input_tokens;
    total.completed_operations += row.completed_operations;
    total.uncertain_operations += row.uncertain_operations;
  }
  return total;
}

const number = (value: number) => value.toLocaleString('zh-CN');
const share = (value: number, total: number) => (total > 0 ? Math.min(1, value / total) : 0);

// Cached tokens are a subset of input, never a third contribution to total usage.
function Charts({ usage }: { usage: Usage }) {
  const {
    input_tokens: input,
    output_tokens: output,
    cached_input_tokens: cached,
    completed_operations: done,
    uncertain_operations: pending,
    metered,
    sent,
  } = usage;
  const total = input + output;
  const hits = share(cached, input);
  const available = metered > 0 || total > 0;
  const inputText = available ? number(input) : '—';
  const outputText = available ? number(output) : '—';
  const cachedText = available ? number(cached) : '—';
  return (
    <div className="attempt-charts">
      <div
        className="attempt-usage"
        role="img"
        aria-label={`输入 ${inputText}，输出 ${outputText}，缓存命中 ${cachedText}`}
      >
        <div className="attempt-chart">
          <div>
            <span>
              输入 <b>{inputText}</b>
            </span>
            <span>
              输出 <b>{outputText}</b>
            </span>
          </div>
          <div className="attempt-track">
            <i className="meter-input" style={{ width: share(input, total) * 100 + '%' }} />
            <i className="meter-output" style={{ width: share(output, total) * 100 + '%' }} />
          </div>
        </div>
        <div className="attempt-chart">
          <div>
            <span>
              缓存命中 <b>{cachedText}</b>
            </span>
            <b>{input ? (hits * 100).toFixed(1) + '%' : '—'}</b>
          </div>
          <div className="attempt-track">
            <i className="meter-hit" style={{ width: hits * 100 + '%' }} />
          </div>
        </div>
      </div>
      <div
        className="attempt-chart"
        role="img"
        aria-label={`操作已确认 ${done}，待核对 ${pending}`}
      >
        <div>
          <span>
            已确认 <b>{done}</b>
          </span>
          <span>
            待核对 <b>{pending}</b>
          </span>
        </div>
        <div className="attempt-track">
          <i className="meter-done" style={{ width: share(done, done + pending) * 100 + '%' }} />
          <i
            className="meter-pending"
            style={{ width: share(pending, done + pending) * 100 + '%' }}
          />
        </div>
      </div>
      {sent > metered ? (
        <span className="attempt-incomplete">{sent - metered} 次请求尚无用量回执</span>
      ) : null}
    </div>
  );
}

export const AttemptMeter = memo(function AttemptMeter({
  attempts,
}: {
  attempts: AgentAttemptMeter[];
}) {
  const total = sum(attempts);
  return (
    <details className="continuation-meter" open>
      <summary>
        <span>
          {attempts.length} 次执行 · {number(total.sent)} 次请求
        </span>
        <strong>
          {total.metered || total.input_tokens || total.output_tokens
            ? number(total.input_tokens + total.output_tokens) + ' tokens'
            : '用量待核对'}
        </strong>
      </summary>
      <Charts usage={total} />
      {attempts.length > 1 ? (
        <details className="attempt-breakdown">
          <summary>分次用量</summary>
          {attempts.map((row, index) => (
            <section key={row.agent_run_id}>
              <strong>
                第 {index + 1} 次 · {row.sent} 次请求
              </strong>
              <Charts usage={row} />
            </section>
          ))}
        </details>
      ) : null}
    </details>
  );
});
