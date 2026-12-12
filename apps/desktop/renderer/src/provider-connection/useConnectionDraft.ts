import { useState } from 'react';
import type { PendingSetting } from '../ui/setting-drafts';
import type { ProviderConnection } from './useProviderConnection';
export function useConnectionDraft(c: ProviderConnection): PendingSetting {
  // A new route has suggested values and no saved endpoint to compare against.
  // Only compare editable fields. Secrets remain in the password control.
  const target = c.editorTarget;
  const fields =
    target === 'new'
      ? JSON.stringify([
          c.apiFormat,
          c.authScheme,
          c.baseUrl,
          c.connectionName,
          c.discoveryMode,
          c.modelsPath,
          c.openAiOrganizationId,
          c.openAiProjectId,
          c.anthropicWorkspaceId,
          c.chatInstructionRole,
          c.chatOutputTokenField,
          c.connectMs,
          c.firstEventMs,
          c.streamIdleMs,
          c.totalMs,
          c.maxParallelRequests,
          c.selectedPresetVariantId,
          c.parameterValues,
        ])
      : '';
  const [opened, setOpened] = useState({ target, fields });
  if (opened.target !== target) setOpened({ target, fields });
  const provider = c.provider.localProvider;
  if (!target)
    return {
      name: '提供商名称',
      dirty: !!provider && c.providerDisplayName !== provider.display_name,
      save: c.renameProvider,
      discard: () =>
        c.setProviderDisplayNameDraft({
          providerId: c.provider.id,
          value: provider?.display_name ?? c.provider.name,
        }),
      blocked:
        c.writeUnavailableReason ??
        (!c.providerDisplayName.trim() ? '请填写提供商名称。' : undefined),
    };
  const changed = target === 'new' ? opened.fields !== fields : c.dirty;
  const key = !!c.existingEndpoint && c.hasSecretDraft;
  return {
    name: key ? '连接和密钥' : '连接配置',
    dirty: changed || c.hasSecretDraft,
    save: key ? c.saveCredential : c.saveEndpoint,
    blocked:
      c.writeUnavailableReason ??
      (changed && key ? '请回到连接设置，分别核对并保存连接和密钥。' : undefined),
  };
}
