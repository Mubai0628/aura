import { useState } from 'react';
import type {
  MemoryDesktopRepairPreview,
  MemoryValidation,
  MemoryVaultRequest,
} from '@aura/contracts/generated';
import { MEMORY_FAILURE } from './memory-words';
import type { useMemory } from './useMemory';

export function useVaultActions(request: MemoryVaultRequest, state: ReturnType<typeof useMemory>) {
  const [validation, setValidation] = useState<MemoryValidation>();
  const [preview, setPreview] = useState<MemoryDesktopRepairPreview>();
  const [notice, setNotice] = useState<string>();
  const [importOpen, setImportOpen] = useState(false);
  const { call, vaultAct, reloadVaults } = state;

  const simple = async (command: 'memory.vault.open_directory' | 'memory.vault.export') => {
    const result = await vaultAct(
      () => call(command, request),
      undefined,
      command === 'memory.vault.export' ? MEMORY_FAILURE.export : MEMORY_FAILURE.openDirectory,
    );
    if (result) setNotice(result.message);
  };

  return {
    validation,
    preview,
    notice,
    importOpen,
    openDirectory: () => void simple('memory.vault.open_directory'),
    exportVault: () => void simple('memory.vault.export'),
    beginImport: () => setImportOpen(true),
    closeImport: (changed: boolean) => {
      setImportOpen(false);
      if (changed) void reloadVaults();
    },
    validate: async () => {
      setPreview(undefined);
      const result = await vaultAct(
        () => call('memory.vault.validate', request),
        undefined,
        MEMORY_FAILURE.validate,
      );
      if (result) setValidation(result);
    },
    previewRepair: async () => {
      setValidation(undefined);
      setPreview(undefined);
      const result = await vaultAct(
        () => call('memory.vault.repair.preview', request),
        undefined,
        MEMORY_FAILURE.preview,
      );
      if (result) setPreview(result);
    },
    applyRepair: async () => {
      if (!preview) return;
      setPreview(undefined);
      const result = await vaultAct(
        () =>
          call('memory.vault.repair.apply', { vault: request, preview_id: preview.preview_token }),
        '修复已应用',
        MEMORY_FAILURE.apply,
      );
      if (result) await reloadVaults();
    },
    closeValidation: () => setValidation(undefined),
    cancelRepair: () => setPreview(undefined),
    rebuild: async () => {
      const result = await vaultAct(
        () => call('memory.vault.rebuild', request),
        '索引已从文件重建',
        MEMORY_FAILURE.rebuild,
      );
      if (result) await reloadVaults();
    },
  };
}
