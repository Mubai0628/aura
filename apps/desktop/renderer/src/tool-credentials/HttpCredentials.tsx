import { useMemo, useState } from 'react';
import type {
  ToolCredentialAuthorityRecordV1,
  ToolDefinitionInstanceView,
  ToolId,
  ToolMutationResultV1,
} from '@aura/contracts/generated';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { answerMissing, connectionCause, refusedAction } from '../agent-session/failure-text';
import { useScopedToolProjection, useScopedToolProjectionFailure } from '../tool-projection-store';
import { projectionNotRead } from '../tool-settings/failure-words';
import { SmallDialog } from '../ui/SmallDialog';
import { CredentialList } from './CredentialList';

/** The keys http.request may send, and the sites each may go to. */
export function HttpCredentials({ toolId, onClose }: { toolId: ToolId; onClose: () => void }) {
  const route = useMemo(
    () =>
      ({
        projection_kind: 'tool_definition',
        projection_scope: { type: 'tool_definition', tool_id: toolId },
      }) as const,
    [toolId],
  );
  const view = useScopedToolProjection(route)?.payload;
  const failure = useScopedToolProjectionFailure(route);
  const instances = view?.versions
    .at(-1)
    ?.instances.filter((instance) => instance.credential_slot_binding != null);
  return (
    <SmallDialog className="credential-dialog" title="HTTP 凭据" onClose={onClose}>
      {instances ? (
        instances.map((instance) => (
          <InstanceCredentials
            key={instance.tool_instance_id}
            instance={instance}
            onChanged={() => window.aura.v1.refreshToolProjection(route)}
          />
        ))
      ) : (
        <p role="status">
          {failure === undefined ? '正在读取凭据…' : projectionNotRead('凭据', failure)}
        </p>
      )}
    </SmallDialog>
  );
}

function InstanceCredentials({
  instance,
  onChanged,
}: {
  instance: ToolDefinitionInstanceView;
  onChanged: () => Promise<unknown>;
}) {
  const slot = instance.credential_slot_binding!;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const change = async (
    failed: (error: unknown) => string,
    operation: () => Promise<ResultEnvelope<ToolMutationResultV1 | null> | string>,
  ) => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const result = await operation();
      if (typeof result === 'string') setError(result);
      else if (!result.ok) setError(failed(result.error));
      await onChanged();
    } catch {
      setError('结果未确认；请关上这里重新打开，核对后再操作。');
    } finally {
      setBusy(false);
    }
  };
  // The choice is bound to what Core offers for this tool now, and to the key that was on screen.
  const use = (record: ToolCredentialAuthorityRecordV1) =>
    change(notUsed, async () => {
      const offered = await window.aura.v1.getToolCredentialCandidates({
        credential_slot_key: slot.slot_key,
        expected_instance_revision: instance.entity_revision,
        placement: slot.placement,
        session_id: null,
        tool_instance_id: instance.tool_instance_id,
        workspace_id: null,
      });
      if (!offered.ok) return offered;
      const { value } = offered;
      const choice = value.candidates.find(
        (candidate) =>
          candidate.credential_id === record.credential_id &&
          candidate.credential_revision === record.credential_revision,
      );
      if (choice === undefined) return `${record.display_name} 现在不能用于这个工具，没有启用。`;
      return window.aura.v1.bindToolInstanceCredential({
        credential_id: choice.credential_id,
        credential_revision: choice.credential_revision,
        credential_slot_key: value.credential_slot_key,
        expected_binding_revision: slot.bound_credential?.binding_revision ?? null,
        expected_candidate_set_revision: value.candidate_set_revision,
        expected_entity_revision: value.instance_revision,
        placement: value.placement,
        ...(value.session_id === undefined ? {} : { session_id: value.session_id }),
        tool_instance_id: value.tool_instance_id,
        ...(value.workspace_id === undefined ? {} : { workspace_id: value.workspace_id }),
      });
    });
  const stop = () =>
    change(notStopped, () =>
      window.aura.v1.clearToolInstanceCredential({
        tool_instance_id: instance.tool_instance_id,
        expected_entity_revision: instance.entity_revision,
        expected_binding_revision: slot.bound_credential!.binding_revision,
      }),
    );
  return (
    <>
      {slot.rebind_required_reason ? (
        <p role="alert">这个工具的凭据要求变了；请核对允许网站，再重新启用要用的凭据。</p>
      ) : null}
      <CredentialList
        bound={slot.rebind_required_reason ? null : slot.bound_credential}
        disabled={busy}
        target={{
          tool_instance_id: instance.tool_instance_id,
          expected_instance_revision: instance.entity_revision,
          credential_slot_key: slot.slot_key,
          placement: slot.placement,
          workspace_id: null,
          session_id: null,
        }}
        onStop={() => void stop()}
        onUse={(record) => void use(record)}
      />
      {error ? <p role="alert">{error}</p> : null}
    </>
  );
}

const unanswered = (error: unknown, done: string): string =>
  `没有等到 Aura Core 的答复（${connectionCause(error)}），${done}；请关上这里重新打开，核对后再操作。`;

const notUsed = (error: unknown): string =>
  answerMissing(error)
    ? unanswered(error, '凭据可能已经启用')
    : refusedAction(error, '凭据没有启用', 'http.request 仍按原来的；请重试。');

const notStopped = (error: unknown): string =>
  answerMissing(error)
    ? unanswered(error, '凭据可能已经停用')
    : refusedAction(error, '凭据没有停用', 'http.request 仍在使用它；请重试。');
