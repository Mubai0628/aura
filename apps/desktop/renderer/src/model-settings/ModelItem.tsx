import type {
  EndpointCredentialState,
  ModelEndpointConfig,
  ModelProfileConfig,
} from '@aura/contracts/generated';
import { useMemo } from 'react';
import { AppIcon } from '../app-icons';
import {
  AvailabilitySkeleton,
  RequestedModelAvailability,
} from '../model-availability/RequestedModelAvailability';
import { useModelAvailability } from '../model-availability/use-model-availability';
import { isProfileReady, profileStatusLabel } from '../model-profile-status';
import { useScopedModelProjection } from '../model-projection-store';
import type { NotificationInput } from '../notification-center-store';
import { availabilityPrerequisite } from '../provider-connection/credential-status';
import { ToolIcon } from '../tool-icon';
import { Item } from '../ui/Items';
import { Stone } from '../ui/Stone';
import type { ModelActions } from './useModelActions';

/**
 * A model on one line: whether it is ready, its window, whether sub-agents may use it, and the
 * buttons to test it, make it the default and edit it. A test's progress stands under the line.
 */
export function ModelItem({
  actions,
  credentialState,
  endpoint,
  isDefault,
  model,
  onEdit,
  onNotify,
  writeUnavailableReason,
}: {
  actions: ModelActions;
  credentialState: EndpointCredentialState | undefined;
  endpoint: ModelEndpointConfig;
  isDefault: boolean;
  model: ModelProfileConfig;
  onEdit: () => void;
  onNotify: (notification: NotificationInput) => void;
  writeUnavailableReason: string | undefined;
}) {
  const operation = useModelAvailability(model, endpoint, onNotify);
  const route = useMemo(
    () =>
      ({
        projection_kind: 'model_profile',
        projection_scope: { model_profile_id: model.id, type: 'model_profile' },
      }) as const,
    [model.id],
  );
  const change = useScopedModelProjection(route, !operation.testing);
  const testing = operation.testing || change?.payload.active_availability_test != null;
  const prerequisite =
    writeUnavailableReason ?? availabilityPrerequisite(endpoint.auth_scheme, credentialState);
  const locked = actions.busyAction !== undefined || writeUnavailableReason !== undefined;
  const ready = isProfileReady(model);
  const { display_name: name, provider_model_name: id } = model;
  const window = model.context.runtime_effective_window_tokens;
  const catalogWindow = model.context.catalog_window_tokens;
  return (
    <Item
      about={id}
      actions={
        <>
          <Stone
            busy={testing}
            disabled={prerequisite !== undefined || testing}
            label={`测试 ${name} 的可用性`}
            tip={prerequisite ?? (testing ? '测试中…' : '测试可用性')}
            onClick={() => void operation.start()}
          >
            <AppIcon name="bolt" />
          </Stone>
          <Stone
            disabled={locked || isDefault}
            label={isDefault ? `${name} 是当前默认` : `将 ${name} 设为默认`}
            tip={isDefault ? '当前默认' : '设为默认'}
            onClick={() => void actions.setDefaultProfile(model)}
          >
            <AppIcon name="bookmark" />
          </Stone>
          <Stone disabled={locked} label={`编辑 ${name}`} tip="编辑" onClick={onEdit}>
            <ToolIcon name="pencil" />
          </Stone>
        </>
      }
      lead={<i aria-hidden="true" className="state-dot" data-tone={ready ? 'ready' : 'warning'} />}
      name={name}
      state={ready ? 'ready' : 'warning'}
      tags={
        <>
          {isDefault ? <b className="tag">默认</b> : null}
          <button
            aria-label={`子 Agent 可用 ${name}`}
            aria-pressed={model.available_for_subagents}
            className="chip"
            disabled={locked}
            type="button"
            onClick={() => void actions.toggleProfileSubagents(model)}
          >
            子 Agent
          </button>
        </>
      }
      value={
        ready ? (
          <span
            title={[
              `可用 ${exact(window)} tokens`,
              catalogWindow == null ? undefined : `目录标称 ${exact(catalogWindow)}`,
            ]
              .filter(Boolean)
              .join('，')}
          >
            {compact(window)} 上下文
          </span>
        ) : (
          profileStatusLabel(model)
        )
      }
    >
      {operation.pending ? (
        <AvailabilitySkeleton />
      ) : operation.accepted === undefined ? null : (
        <RequestedModelAvailability
          key={operation.accepted.model_availability_test_id}
          accepted={operation.accepted}
          onNotify={onNotify}
          onTerminal={operation.complete}
        />
      )}
    </Item>
  );
}

const exact = (tokens: number) => new Intl.NumberFormat('zh-CN').format(tokens);
const compact = (tokens: number) =>
  new Intl.NumberFormat('zh-CN', { notation: 'compact', maximumFractionDigits: 1 }).format(tokens);
