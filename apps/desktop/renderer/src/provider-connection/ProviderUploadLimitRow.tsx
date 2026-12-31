import { NumberRow } from '../ui/NumberRow';
import { notifyFailure } from './notices';
import type { ProviderConnection } from './useProviderConnection';

export const DEFAULT_UPLOAD_LIMIT_MIB = 128;
export const MIN_UPLOAD_LIMIT_MIB = 16;
export const MAX_UPLOAD_LIMIT_MIB = 4096;

/** Per-provider upload ceiling control (MiB per 60-second window). */
export function ProviderUploadLimitRow({ connection }: { connection: ProviderConnection }) {
  const { provider, settings, busy, setBusy, writesDisabled, onNotify, onSaved } = connection;
  const localProvider = provider.localProvider;
  if (localProvider === undefined) return null;

  const savedLimit = localProvider.upload_limit_mib_per_minute ?? DEFAULT_UPLOAD_LIMIT_MIB;
  const saveLimit = async (nextLimit: number): Promise<boolean> => {
    if (busy || writesDisabled) return false;
    setBusy?.(true);
    try {
      const result = await window.aura.v1.setModelProviderUploadLimit({
        expected_revision: settings.models_revision,
        provider_id: localProvider.id,
        upload_limit_mib_per_minute: nextLimit,
      });
      if (!result.ok) {
        if (onNotify !== undefined) {
          notifyFailure(onNotify, '上传上限未保存', 'model-provider-upload-limit', result.error);
        }
        return false;
      }
      await onSaved?.();
      onNotify?.({
        dedupeKey: `model-provider-upload-limit:${result.value.value.id}:${result.value.revision}`,
        message: `服务商 ${result.value.value.display_name} 的每分钟上传上限已保存为 ${result.value.value.upload_limit_mib_per_minute ?? nextLimit} MiB。`,
        title: '上传上限已更新',
        tone: 'success',
      });
      return true;
    } finally {
      setBusy?.(false);
    }
  };

  return (
    <NumberRow
      disabled={busy || writesDisabled}
      hint="该服务商每 60 秒最多上传的模型请求总量"
      max={MAX_UPLOAD_LIMIT_MIB}
      min={MIN_UPLOAD_LIMIT_MIB}
      name="每分钟上传上限"
      step={1}
      unit="MiB / 分钟"
      value={savedLimit}
      onSave={saveLimit}
    />
  );
}
