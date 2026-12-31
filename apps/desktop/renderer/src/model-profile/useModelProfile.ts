import type {
  ModelEndpointConfig,
  ModelProfileConfig,
  ModelSettingsProjection,
  ReasoningEffort,
} from '@aura/contracts/generated';
import { useState } from 'react';
import {
  DEFAULT_COMPACTION_THRESHOLD_PERCENT,
  maxOutputTokensForWindow,
  profileFieldIssues,
  type ProfileField,
} from '../model-profile-fields';
import type { NotificationInput } from '../notification-center-store';
import { modelFailureText } from '../provider-connection/model-failure-words';
import { levelToSend } from '../reasoning-effort';
import { speedModesOf } from '../speed-mode';

export interface ModelProfileProps {
  endpoint: ModelEndpointConfig;
  onClose: () => void;
  onNotify: (notification: NotificationInput) => void;
  onSaved: () => Promise<void>;
  /** The model being edited; a new one is made without it. */
  profile?: ModelProfileConfig | undefined;
  settings: ModelSettingsProjection;
  writeUnavailableReason?: string | undefined;
}

/** Every thinking level, lowest first, in the order the settings list them. */
export const ALL_LEVELS: readonly ReasoningEffort[] = [
  'off',
  'minimal',
  'low',
  'medium',
  'high',
  'xhigh',
  'max',
];

/** A model's settings as they are typed, and saving them. */
export function useModelProfile({
  endpoint,
  onNotify,
  onSaved,
  profile,
  settings,
  writeUnavailableReason,
}: ModelProfileProps) {
  const [providerModelName, setProviderModelName] = useState(profile?.provider_model_name ?? '');
  const [displayName, setDisplayName] = useState(profile?.display_name ?? '');
  const [notes, setNotes] = useState(profile?.notes ?? '');
  // The field shows the window the model really gets until the user changes it, so a profile
  // read again after a save shows the new value.
  const effectiveWindow = profile?.context.runtime_effective_window_tokens;
  const [contextEdit, setContextEdit] = useState<number | ''>();
  const contextWindow = contextEdit ?? effectiveWindow ?? '';
  const [maxOutputTokens, setMaxOutputTokens] = useState<number | ''>(
    profile?.request_defaults.max_output_tokens ?? '',
  );
  const [compactionThresholdPercent, setCompactionThresholdPercent] = useState<number | ''>(
    profile?.context.compaction_threshold_percent ?? DEFAULT_COMPACTION_THRESHOLD_PERCENT,
  );
  const [historicalTokens, setHistoricalTokens] = useState(
    profile?.context.historical_snapshot_max_tokens ?? 1024,
  );
  const [summaryMode, setSummaryMode] = useState<'auto' | 'custom'>(
    profile?.context.summary_length_mode ?? (historicalTokens === 1024 ? 'auto' : 'custom'),
  );
  const suggestedTokens = Math.min(
    12_000,
    Math.max(3_000, Math.floor((Number(contextWindow) * 3) / 100)),
  );
  const [temperature, setTemperature] = useState<number | ''>(
    profile?.request_defaults.temperature ?? '',
  );
  const [topP, setTopP] = useState<number | ''>(profile?.request_defaults.top_p ?? '');
  // The thinking levels this model offers, and the one its profile names.
  const reasoningLevels =
    settings.reasoning_efforts?.find((entry) => entry.model_profile_id === profile?.id)
      ?.reasoning_efforts ?? [];
  const storedLevel = profile?.request_defaults.reasoning_effort ?? null;
  // Shown as the level the model is sent.
  const [reasoningEffort, setReasoningEffort] = useState<ReasoningEffort | null>(
    storedLevel === null ? null : levelToSend(storedLevel, reasoningLevels),
  );
  // The levels the model offers can be listed here, for a
  // model the catalog does not know or knows wrongly; once changed, the list is the profile's own.
  // Until then it follows Core's, which a newly chosen catalog entry changes.
  const [ownList, setOwnList] = useState<ReasoningEffort[] | null>(
    profile?.request_defaults.reasoning_efforts ?? null,
  );
  const offered = ownList ?? reasoningLevels;
  const toggleLevel = (level: ReasoningEffort) => {
    const next = offered.includes(level)
      ? offered.filter((each) => each !== level)
      : ALL_LEVELS.filter((each) => each === level || offered.includes(each));
    setOwnList(next);
    if (reasoningEffort !== null && !next.includes(reasoningEffort)) setReasoningEffort(null);
  };
  // Whether the model is sent images (the browser's screenshots). Unset sends them, unless the catalog knows the model takes none.
  const [imageInput, setImageInput] = useState<boolean | null>(
    profile?.request_defaults.image_input ?? null,
  );
  const catalogImages = !(
    profile?.catalog?.match_state === 'matched' &&
    !profile.catalog.snapshot.input_modalities.includes('image')
  );
  // Whether a conversation may choose, in the composer, the speed modes the model's catalog
  // entry offers; shown only for a model whose entry offers any.
  const speedModes = speedModesOf(settings, profile?.id);
  const [allowSpeed, setAllowSpeed] = useState(
    profile?.request_defaults.allow_speed_modes ?? false,
  );
  const [enabled, setEnabled] = useState(profile?.enabled ?? true);
  // Compare the editable profile fields with the dialog's opening state, not
  // a projection that could arrive while the user is typing. Only a changed
  // window has a separate write command.
  const fields = [
    providerModelName,
    displayName,
    notes,
    enabled,
    summaryMode,
    historicalTokens,
    compactionThresholdPercent,
    maxOutputTokens,
    temperature,
    topP,
    reasoningEffort,
    ownList,
    imageInput,
    allowSpeed,
  ];
  const [originalFields] = useState(fields);
  const fieldsChanged = JSON.stringify(fields) !== JSON.stringify(originalFields);
  const [busy, setBusy] = useState(false);
  // Fields changed in this dialog: an empty name is marked once it was edited, so a new
  // profile does not open with every field marked.
  const [edited, setEdited] = useState<ReadonlySet<ProfileField>>(() => new Set());
  const markEdited = (field: ProfileField) =>
    setEdited((current) => (current.has(field) ? current : new Set(current).add(field)));
  const resolvedWindow =
    typeof contextWindow === 'number' && contextWindow > 0 ? contextWindow : (effectiveWindow ?? 0);
  const maxOutputLimit = resolvedWindow > 0 ? maxOutputTokensForWindow(resolvedWindow) : undefined;
  const issues = profileFieldIssues({
    compactionThresholdPercent,
    contextWindow,
    displayName,
    effectiveWindow,
    historicalTokens: summaryMode === 'auto' ? suggestedTokens : historicalTokens,
    maxOutputTokens,
    providerModelName,
  });
  const firstIssue = Object.values(issues)[0];
  const valid = firstIssue === undefined;
  const shownIssue = (field: ProfileField): string | undefined => {
    const issue = issues[field];
    if (issue === undefined) return undefined;
    const required = field === 'provider_model_name' || field === 'display_name';
    return !required || edited.has(field) ? issue : undefined;
  };
  // Why 保存 is grey: the connection to Core first, then the first field to fix.
  const saveBlocked = busy ? undefined : (writeUnavailableReason ?? firstIssue);

  const save = async () => {
    if (!valid || busy || writeUnavailableReason !== undefined) return false;
    setBusy(true);
    const changedWindow =
      profile !== undefined && contextEdit !== undefined && contextEdit !== effectiveWindow;
    const windowOnly = changedWindow && !fieldsChanged;
    const targetWindow =
      changedWindow && profile !== undefined
        ? contextEdit === ''
          ? (profile.context.catalog_window_tokens ?? 128_000)
          : contextEdit
        : (effectiveWindow ?? 0);
    const growWindowFirst =
      changedWindow &&
      fieldsChanged &&
      targetWindow > (effectiveWindow ?? 0) &&
      typeof maxOutputTokens === 'number' &&
      maxOutputTokens > maxOutputTokensForWindow(effectiveWindow ?? 0);

    const writeWindow = async (expectedRevision: string) => {
      if (!changedWindow || profile === undefined)
        return { ok: true as const, revision: expectedRevision };
      const written =
        contextEdit === ''
          ? await window.aura.v1.clearModelContextWindowOverride({
              expected_revision: expectedRevision,
              model_profile_id: profile.id,
            })
          : await window.aura.v1.correctModelContextWindow({
              expected_revision: expectedRevision,
              model_profile_id: profile.id,
              window_tokens: contextEdit,
            });
      if (!written.ok) {
        return { ok: false as const, error: written.error };
      }
      return { ok: true as const, revision: written.value.revision };
    };

    const writeProfile = async (expectedRevision: string) => {
      if (windowOnly) return { ok: true as const, revision: expectedRevision, value: undefined };
      const result =
        profile === undefined
          ? await window.aura.v1.createModelProfile({
              expected_revision: expectedRevision,
              input: {
                context_window_tokens: contextWindow === '' ? null : contextWindow,
                display_name: displayName,
                endpoint_id: endpoint.id,
                notes: notes === '' ? null : notes,
                provider_model_name: providerModelName,
              },
            })
          : await window.aura.v1.updateModelProfile({
              compaction_threshold_percent:
                compactionThresholdPercent === ''
                  ? DEFAULT_COMPACTION_THRESHOLD_PERCENT
                  : compactionThresholdPercent,
              display_name: displayName,
              enabled,
              expected_revision: expectedRevision,
              summary_length_mode: summaryMode,
              historical_snapshot_max_tokens: summaryMode === 'auto' ? 1024 : historicalTokens,
              model_profile_id: profile.id,
              notes: notes === '' ? null : notes,
              request_defaults: {
                chat_instruction_role: profile.request_defaults.chat_instruction_role ?? null,
                chat_output_token_field: profile.request_defaults.chat_output_token_field ?? null,
                max_output_tokens: maxOutputTokens === '' ? null : maxOutputTokens,
                temperature: temperature === '' ? null : temperature,
                top_p: topP === '' ? null : topP,
                reasoning_effort: reasoningEffort,
                ...(ownList === null ? {} : { reasoning_efforts: ownList }),
                image_input: imageInput,
                allow_speed_modes: allowSpeed,
                // A mode the profile named before each turn chose its own goes with the save.
                speed_mode: null,
              },
            });
      if (!result.ok) {
        return { ok: false as const, error: result.error };
      }
      return { ok: true as const, revision: result.value.revision, value: result.value.value };
    };

    let revision = settings.models_revision;
    let savedValue = profile;
    if (growWindowFirst) {
      const win = await writeWindow(revision);
      if (!win.ok) {
        setBusy(false);
        await onSaved();
        onNotify({
          dedupeKey: `上下文窗口未保存:${win.error.code}`,
          message: modelFailureText(win.error),
          title: '上下文窗口未保存',
          tone: 'danger',
        });
        return false;
      }
      revision = win.revision;
      const prof = await writeProfile(revision);
      if (!prof.ok) {
        setBusy(false);
        await onSaved();
        notifyFailure(onNotify, '模型配置未保存', prof.error);
        return false;
      }
      revision = prof.revision;
      savedValue = prof.value ?? savedValue;
    } else {
      const prof = await writeProfile(revision);
      if (!prof.ok) {
        setBusy(false);
        notifyFailure(onNotify, '模型配置未保存', prof.error);
        return false;
      }
      revision = prof.revision;
      savedValue = prof.value ?? savedValue;
      const win = await writeWindow(revision);
      if (!win.ok) {
        setBusy(false);
        await onSaved();
        onNotify({
          dedupeKey: `上下文窗口未保存:${win.error.code}`,
          message: (windowOnly ? '' : '其他设置已保存。') + modelFailureText(win.error),
          title: '上下文窗口未保存',
          tone: 'danger',
        });
        return false;
      }
      revision = win.revision;
    }
    await onSaved();
    const saved = savedValue!;
    setBusy(false);
    onNotify({
      dedupeKey: `model-profile-saved:${saved.id}:${revision}`,
      message: `${saved.display_name} 已保存。`,
      title: '模型配置已保存',
      tone: 'success',
    });
    return true;
  };

  const clearContext = async (runtime: boolean) => {
    if (profile === undefined || busy || writeUnavailableReason !== undefined) return;
    setBusy(true);
    const result = runtime
      ? await window.aura.v1.resetModelRuntimeContextWindow({
          expected_revision: settings.models_revision,
          model_profile_id: profile.id,
        })
      : await window.aura.v1.clearModelContextWindowOverride({
          expected_revision: settings.models_revision,
          model_profile_id: profile.id,
        });
    setBusy(false);
    if (!result.ok) {
      notifyFailure(onNotify, '上下文窗口未重置', result.error);
      return;
    }
    await onSaved();
    setContextEdit(undefined);
  };

  return {
    providerModelName,
    setProviderModelName,
    displayName,
    setDisplayName,
    notes,
    setNotes,
    contextWindow,
    setContextEdit,
    maxOutputTokens,
    setMaxOutputTokens,
    maxOutputLimit,
    compactionThresholdPercent,
    setCompactionThresholdPercent,
    historicalTokens,
    setHistoricalTokens,
    summaryMode,
    setSummaryMode,
    suggestedTokens,
    temperature,
    setTemperature,
    topP,
    setTopP,
    reasoningEffort,
    setReasoningEffort,
    offered,
    toggleLevel,
    imageInput,
    setImageInput,
    catalogImages,
    speedModes,
    allowSpeed,
    setAllowSpeed,
    enabled,
    setEnabled,
    busy,
    valid,
    markEdited,
    shownIssue,
    changed:
      fieldsChanged || (contextEdit !== undefined && contextEdit !== (effectiveWindow ?? '')),
    saveBlocked,
    save,
    clearContext,
  };
}

export type ModelProfileDraft = ReturnType<typeof useModelProfile>;

const notifyFailure = (
  notify: (notification: NotificationInput) => void,
  title: string,
  error: { code: string; message: string },
) => {
  notify({
    dedupeKey: `${title}:${error.code}`,
    message: modelFailureText(error),
    title,
    tone: 'danger',
  });
};
