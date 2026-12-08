import type { ModelProfileConfig } from '@aura/contracts/generated';
import { useState } from 'react';
import type { ProviderConfigurationView } from '../model-settings-types';
import type { useModelSettingsControl } from '../model-settings-store';
import type { NotificationInput } from '../notification-center-store';
import {
  CATALOG_ENTRY_MISSING,
  CATALOG_ENTRY_UPDATED,
  modelFailureText,
} from '../provider-connection/model-failure-words';

/** What the models page can do to a model or to all of a provider's, one thing at a time. */
export function useModelActions(
  modelControl: ReturnType<typeof useModelSettingsControl>,
  onNotify: (notification: NotificationInput) => void,
) {
  const [busyAction, setBusyAction] = useState<string>();
  const writesUnavailable = modelControl.writeUnavailableReason !== undefined;

  const setDefaultProfile = async (profile: ModelProfileConfig) => {
    if (busyAction !== undefined || writesUnavailable) return;
    setBusyAction(`default:${profile.id}`);
    const result = await window.aura.v1.setDefaultModel({
      expected_revision: modelControl.settings?.aura_revision ?? '0',
      model_profile_id: profile.id,
    });
    setBusyAction(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '默认模型未更新', result.error);
      return;
    }
    await modelControl.refresh();
    onNotify({
      dedupeKey: `default-model:${profile.id}:${result.value.revision}`,
      message: `${profile.display_name} 只会作为后续新会话的默认模型；现有会话绑定保持不变。`,
      title: '默认模型已更新',
      tone: 'success',
    });
  };

  const toggleProfileSubagents = async (profile: ModelProfileConfig) => {
    if (busyAction !== undefined || modelControl.settings === undefined || writesUnavailable)
      return;
    setBusyAction(`subagent:${profile.id}`);
    const result = await window.aura.v1.setModelProfileSubagentAvailability({
      available_for_subagents: !profile.available_for_subagents,
      expected_revision: modelControl.settings.models_revision,
      model_profile_id: profile.id,
    });
    setBusyAction(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '子 Agent 可用性未更新', result.error);
      return;
    }
    await modelControl.refresh();
  };

  const toggleProviderSubagents = async (provider: ProviderConfigurationView) => {
    if (
      busyAction !== undefined ||
      modelControl.settings === undefined ||
      provider.localProvider === undefined ||
      provider.models.length === 0 ||
      writesUnavailable
    ) {
      return;
    }
    const enable = provider.models.some((profile) => !profile.available_for_subagents);
    setBusyAction(`provider-subagent:${provider.localProvider.id}`);
    const result = await window.aura.v1.setProviderModelsSubagentAvailability({
      available_for_subagents: enable,
      expected_revision: modelControl.settings.models_revision,
      provider_id: provider.localProvider.id,
    });
    setBusyAction(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '服务商的子 Agent 设置未更新', result.error);
      return;
    }
    // Models without an output limit are left as they were; the user is told which.
    const skipped = result.value.skipped_model_profile_ids ?? [];
    if (skipped.length)
      onNotify({
        dedupeKey: `provider-subagent-skipped:${provider.localProvider.id}:${result.value.revision}`,
        message: `没有设最大输出上限，未允许子 Agent 使用：${provider.models
          .filter((profile) => skipped.includes(profile.id))
          .map((profile) => profile.display_name)
          .join('、')}`,
        title: '部分模型未允许',
        tone: 'warning',
      });
    await modelControl.refresh();
  };

  /** Answers whether the model is gone. */
  const deleteProfile = async (profile: ModelProfileConfig): Promise<boolean> => {
    if (busyAction !== undefined || modelControl.settings === undefined || writesUnavailable) {
      return false;
    }
    setBusyAction(`delete:${profile.id}`);
    const result = await window.aura.v1.deleteModelProfile({
      expected_revision: modelControl.settings.models_revision,
      model_profile_id: profile.id,
    });
    setBusyAction(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '模型配置未删除', result.error);
      return false;
    }
    await modelControl.refresh();
    onNotify({
      dedupeKey: `model-profile-deleted:${profile.id}:${result.value.revision}`,
      message: `${profile.display_name} 已从本地模型配置删除。`,
      title: '模型配置已删除',
      tone: 'success',
    });
    return true;
  };

  const applyCatalogUpdate = async (profile: ModelProfileConfig) => {
    if (
      busyAction !== undefined ||
      modelControl.settings === undefined ||
      writesUnavailable ||
      profile.catalog === null ||
      profile.catalog === undefined
    ) {
      return;
    }
    setBusyAction(`catalog-update:${profile.id}`);
    const pageResult = await window.aura.v1.getModelCatalogProvider({
      after_model_id: null,
      catalog_provider_id: profile.catalog.catalog_provider_id,
      expected_catalog_revision: modelControl.catalog?.catalog_revision ?? null,
      limit: 100,
      query: profile.catalog.catalog_model_id,
    });
    if (!pageResult.ok) {
      setBusyAction(undefined);
      notifyFailure(onNotify, '目录信息未读取', pageResult.error, true);
      return;
    }
    const catalogModel = pageResult.value.models.find(
      (view) => view.model.catalog_model_id === profile.catalog?.catalog_model_id,
    );
    if (catalogModel === undefined) {
      setBusyAction(undefined);
      onNotify({
        dedupeKey: `catalog-model-missing:${profile.id}`,
        message: CATALOG_ENTRY_MISSING,
        title: '目录里没有这个模型',
        tone: 'warning',
      });
      return;
    }
    const result = await window.aura.v1.applyModelProfileCatalogUpdate({
      expected_catalog_object_hash: catalogModel.catalog_object_hash,
      expected_catalog_revision: pageResult.value.catalog_revision,
      expected_model_profile_revision: profile.revision,
      expected_models_revision: modelControl.settings.models_revision,
      model_profile_id: profile.id,
    });
    setBusyAction(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '目录信息未更新', result.error);
      return;
    }
    await modelControl.refresh();
    onNotify({
      dedupeKey: `catalog-model-updated:${profile.id}:${result.value.revision}`,
      message: CATALOG_ENTRY_UPDATED,
      title: '目录信息已更新',
      tone: 'success',
    });
  };

  return {
    busyAction,
    setDefaultProfile,
    toggleProfileSubagents,
    toggleProviderSubagents,
    deleteProfile,
    applyCatalogUpdate,
  };
}

export type ModelActions = ReturnType<typeof useModelActions>;

const notifyFailure = (
  notify: (notification: NotificationInput) => void,
  title: string,
  error: { code: string; message: string },
  read = false,
) => {
  notify({
    dedupeKey: `${title}:${error.code}`,
    message: modelFailureText(error, read),
    title,
    tone: 'danger',
  });
};
