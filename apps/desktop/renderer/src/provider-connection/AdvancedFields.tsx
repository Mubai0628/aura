import { FormRow, FormRows } from '../ui/FormRow';
import type { ProviderConnection } from './useProviderConnection';

/** A connection's timeouts, its limit of requests at once, and the ids some accounts need. */
export function AdvancedFields({ connection }: { connection: ProviderConnection }) {
  const { clearServerFieldError, controlValidationProps, renderFieldIssue } = connection;
  const numbers = [
    ['connect_ms', '连接超时', '毫秒', connection.connectMs, connection.setConnectMs],
    ['first_event_ms', '首字超时', '毫秒', connection.firstEventMs, connection.setFirstEventMs],
    ['stream_idle_ms', '停顿超时', '毫秒', connection.streamIdleMs, connection.setStreamIdleMs],
    [
      'max_parallel_model_requests',
      '同时请求',
      '个',
      connection.maxParallelRequests,
      connection.setMaxParallelRequests,
    ],
  ] as const;
  const ids = connection.allRoutesSelected
    ? []
    : connection.apiFormat === 'anthropic_messages'
      ? ([
          [
            'Workspace ID',
            'Anthropic Workspace ID',
            connection.anthropicWorkspaceId,
            connection.setAnthropicWorkspaceId,
          ],
        ] as const)
      : ([
          [
            '组织 ID',
            'OpenAI Organization ID',
            connection.openAiOrganizationId,
            connection.setOpenAiOrganizationId,
          ],
          [
            '项目 ID',
            'OpenAI Project ID',
            connection.openAiProjectId,
            connection.setOpenAiProjectId,
          ],
        ] as const);
  return (
    <FormRows>
      {numbers.map(([field, name, unit, value, set]) => (
        <FormRow key={field} issue={renderFieldIssue(field)} name={name} unit={unit}>
          <input
            {...controlValidationProps(field)}
            aria-label={name}
            min="1"
            type="number"
            value={Number.isNaN(value) ? '' : value}
            onChange={(event) => {
              clearServerFieldError(field);
              set(event.target.valueAsNumber);
            }}
          />
        </FormRow>
      ))}
      <FormRow issue={renderFieldIssue('total_ms')} name="总时限" unit="毫秒">
        <input
          {...controlValidationProps('total_ms')}
          aria-label="总时限"
          min="1"
          placeholder="不限"
          type="number"
          value={connection.totalMs}
          onChange={(event) => {
            clearServerFieldError('total_ms');
            connection.setTotalMs(event.target.value === '' ? '' : event.target.valueAsNumber);
          }}
        />
      </FormRow>
      {ids.map(([name, label, value, set]) => (
        <FormRow key={label} hint={label} name={name}>
          <input
            aria-label={label}
            className="small-field"
            placeholder="可选"
            type="text"
            value={value}
            onChange={(event) => set(event.target.value)}
          />
        </FormRow>
      ))}
    </FormRows>
  );
}
