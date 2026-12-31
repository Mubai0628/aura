import type { PermissionMode } from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import { ConfirmationDialog } from './ConfirmationDialog';
import { ResizableComposer } from './ResizableComposer';
import { readSessionModelSelector } from './model-projection-store';
import {
  getComposerDraft,
  updateComposerDraft,
  type ComposerDraft,
} from './agent-session/composer-drafts';
import { rememberFirstTitle } from './agent-session/session-titles';
import { useDraftModelChoices } from './agent-session/useDraftModelChoices';
import {
  NotSent,
  preparationFailure,
  sessionCreateFailure,
} from './agent-session/first-send-failure';
import { isUnconfirmedCommandOutcome } from '../../shared/ipc-request-failure';
import { PERMISSION_MODE_NAMES } from './security/permission-mode-names';
import { OceanBackdrop } from './ocean/OceanBackdrop';
import { ConversationAttachments } from './composer-attachments/ConversationAttachments';
import { FULL_ACCESS_DELETES } from './security/full-access-notice';
import { SendingMessage } from './agent-session/SendingMessage';
import { useFirstMessage } from './agent-session/first-message';
import { useSending } from './agent-session/sending';
import { prefetchAgentSession } from './agent-session/useAgentSession';
import type { SessionNavigationItem } from './app-shell-types';
import { otherConversations } from './composer-references/conversations';
import { useWindowShortcuts } from './shortcuts/useShortcut';

const MODEL_NOT_CHOSEN = '模型没有选上';
const MODEL_NEXT = '请再点发送，仍不行请到设置里检查这个模型。';

export function NewSessionView({
  draft,
  onOpenSettings,
  onSending,
  onAccepted,
  onInspect,
  conversations,
}: {
  draft: ComposerDraft;
  onOpenSettings: (section: 'models' | 'general' | 'tools' | 'memory') => void;
  /** The first message is on its way, before its conversation is made. */
  onSending?: ((localId: string) => void) | undefined;
  onAccepted: (localId: string, sessionId: string) => void;
  onInspect: (sessionId: string) => void;
  /** The conversations of its workspace, which its message may refer to with "@". */
  conversations?: readonly SessionNavigationItem[] | undefined;
}) {
  const catalog = useDraftModelChoices();
  useWindowShortcuts({
    focusComposer: () => {
      document.getElementById('aura-composer')?.focus();
    },
  });
  const sending = useSending(draft.id);
  const { composer, place, remember, arrived } = useFirstMessage(
    sending !== undefined,
    sending?.flight,
  );
  const [defaultMode, setDefaultMode] = useState<PermissionMode>();
  const [confirmFull, setConfirmFull] = useState(false);
  const binding = useRef<{ sessionId: string; revision: string; modelId: string } | undefined>(
    undefined,
  );
  useEffect(() => {
    let active = true;
    void window.aura.v1
      .getPermissionDefaults()
      .then((result) => {
        if (active && result.ok) setDefaultMode(result.value.mode);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);
  const prepare = async (modelId: string) => {
    onSending?.(draft.id);
    const current = getComposerDraft(draft.id) ?? draft;
    let id = current.serverSessionId;
    if (!id) {
      const result = await window.aura.v1.createSession({
        workspace_id: draft.workspaceId!,
        title: '',
      });
      if (!result.ok) {
        const text = sessionCreateFailure(result.error);
        throw isUnconfirmedCommandOutcome(result.error) ? new Error(text) : new NotSent(text);
      }
      id = result.value.session_id;
      updateComposerDraft(draft.id, { serverSessionId: id });
    }
    const selector =
      binding.current?.sessionId === id
        ? binding.current
        : await readSessionModelSelector(id).then(
            (value) => ({
              sessionId: id,
              revision: value.payload.binding_revision,
              modelId: value.payload.selected_model_profile_id ?? '',
            }),
            (reason: unknown) => {
              throw new NotSent(preparationFailure(reason, MODEL_NOT_CHOSEN, MODEL_NEXT));
            },
          );
    if (selector.modelId !== modelId) {
      const result = await window.aura.v1.setSessionModelBinding({
        session_id: id,
        model_profile_id: modelId,
        expected_revision: selector.revision,
      });
      if (!result.ok) {
        // The next send reads the conversation's model again.
        binding.current = undefined;
        throw new NotSent(preparationFailure(result.error, MODEL_NOT_CHOSEN, MODEL_NEXT));
      }
      binding.current = { sessionId: id, revision: result.value.revision, modelId };
    }
    if (current.permissionMode) {
      const notSet = `权限没有设成「${PERMISSION_MODE_NAMES[current.permissionMode]}」`;
      const permission = await window.aura.v1.getSessionPermissionState({ session_id: id });
      if (!permission.ok) throw new NotSent(preparationFailure(permission.error, notSet));
      if (permission.value.mode !== current.permissionMode) {
        const result = await window.aura.v1.setSessionPermissionMode({
          session_id: id,
          mode: current.permissionMode,
          expected_revision: permission.value.revision,
        });
        if (!result.ok) throw new NotSent(preparationFailure(result.error, notSet));
      }
    }
    if (current.allowSubagents !== undefined) {
      const failure = '未能确认本会话的子 Agent 设置';
      try {
        const policy = await window.aura.v1.readSessionAgentPolicy({ session_id: id });
        if (!policy.ok) throw policy.error;
        if (policy.value.session_id !== id) throw new Error(failure);
        if (policy.value.allow_proactive_temporary_agents !== current.allowSubagents) {
          const saved = await window.aura.v1.setSessionAgentPolicy({
            session_id: id,
            expected_revision: policy.value.revision,
            allow_proactive_temporary_agents: current.allowSubagents,
          });
          if (!saved.ok) throw saved.error;
          if (
            saved.value.session_id !== id ||
            saved.value.allow_proactive_temporary_agents !== current.allowSubagents
          ) {
            throw new Error(failure);
          }
        }
      } catch (error) {
        throw new NotSent(preparationFailure(error, failure));
      }
    }
    return id;
  };
  return (
    <ConversationAttachments
      key={draft.id}
      className="conversation-workspace new-session-workspace"
      draftKey={draft.id}
      draftWorkspaceId={draft.workspaceId}
    >
      <header className="conversation-header">
        <h2>新会话</h2>
      </header>
      <div className="new-session-body" data-sent={sending ? '' : undefined}>
        <OceanBackdrop />
        <div aria-hidden={sending ? true : undefined} className="new-session-welcome">
          <span>AURA</span>
          {/* No subtitle under the title. */}
          <h1>从一个想法开始</h1>
        </div>
        {sending ? (
          <div className="conversation-scroll new-session-sending" ref={place}>
            <div className="conversation-column">
              <div className="agent-conversation">
                <SendingMessage sending={sending} />
              </div>
            </div>
          </div>
        ) : null}
        <div
          className="new-session-composer"
          ref={composer}
          onClickCapture={remember}
          onKeyDownCapture={(event) => {
            if (event.key === 'Enter') remember();
          }}
        >
          {draft.serverSessionId && draft.needsReview && (
            <button
              type="button"
              className="draft-inspect"
              onClick={() => onInspect(draft.serverSessionId!)}
            >
              查看消息历史与队列
            </button>
          )}
          <ResizableComposer
            sessionId={draft.id}
            queuePending={false}
            onChanged={() => undefined}
            onStop={async () => undefined}
            demoMode={false}
            modelSelector={undefined}
            draftModelPicker={{ ...catalog, selectedId: draft.modelId ?? catalog.defaultId }}
            draftAgentPolicy={{
              allowed: draft.allowSubagents ?? false,
              onChange: (allowSubagents) => updateComposerDraft(draft.id, { allowSubagents }),
            }}
            preparation={{
              prepare,
              accepted: async (id, text) => {
                rememberFirstTitle(id, text);
                // Core has the message: the draft no longer keeps it while it travels.
                updateComposerDraft(draft.id, { text: '' });
                prefetchAgentSession(id);
                await arrived();
                onAccepted(draft.id, id);
              },
            }}
            onSelectModel={async (modelId) => {
              updateComposerDraft(draft.id, { modelId });
            }}
            onOpenModelSettings={() => onOpenSettings('models')}
            onOpenPromptInspector={() => undefined}
            onOpenSecuritySettings={() => onOpenSettings('general')}
            onSetPermissionMode={async (mode) => {
              if (mode === 'full_access') setConfirmFull(true);
              else updateComposerDraft(draft.id, { permissionMode: mode });
            }}
            permissionMode={draft.permissionMode ?? defaultMode}
            promptInspector={undefined}
            workspaceId={draft.workspaceId}
            onOpenSettings={onOpenSettings}
            conversations={otherConversations(conversations, draft.serverSessionId)}
          />
        </div>
      </div>
      {confirmFull && (
        <ConfirmationDialog
          busy={false}
          title="启用本会话的完全访问"
          titleId="draft-full-access-title"
          confirmLabel="启用完全访问"
          description={`模型可联网，并在已授权范围内修改或删除文件。请仅对你信任的任务启用。${FULL_ACCESS_DELETES}`}
          onCancel={() => setConfirmFull(false)}
          onConfirm={() => {
            updateComposerDraft(draft.id, { permissionMode: 'full_access' });
            setConfirmFull(false);
          }}
        />
      )}
    </ConversationAttachments>
  );
}
