import { userMessage } from '../agent-session/user-message';
import { MemoryRequestFailed, codeOf, failureOf, type MemoryFailure } from './memory-words';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type {
  MemoryDesktopSnapshot,
  MemorySettingsSnapshot,
  WorkspaceId,
} from '@aura/contracts/generated';
import type {
  MemoryMainCommand,
  MemoryMainParams,
  MemoryMainResult,
} from '../../../shared/memory-api';
type VaultView = { workspaceId: WorkspaceId | undefined; coreReady: boolean };
type Notice = { view?: VaultView; error?: string; message?: string };

export function useMemory(coreReady: boolean, workspaceId: WorkspaceId | undefined) {
  const view = useMemo<VaultView>(() => ({ workspaceId, coreReady }), [workspaceId, coreReady]);
  const activeView = useRef(view);
  useLayoutEffect(() => {
    activeView.current = view;
  }, [view]);
  const [vaults, setVaults] = useState<{
    view: VaultView;
    snapshot?: MemoryDesktopSnapshot;
    error?: string;
  }>();
  const [settings, setSettings] = useState<MemorySettingsSnapshot>();
  const [settingsError, setSettingsError] = useState<string>();
  const [notice, setNotice] = useState<Notice>();
  const [busy, setBusy] = useState(false);
  const vaultGeneration = useRef(0);
  const settingsGeneration = useRef(0);
  const locked = useRef(false);
  const call = useCallback(
    async <C extends MemoryMainCommand>(
      command: C,
      params: MemoryMainParams[C],
    ): Promise<MemoryMainResult[C]> => {
      if (!coreReady || !window.aura?.v1.memory)
        throw new Error('Core 尚未就绪，请等待连接后重试。');
      const result = await window.aura.v1.memory.invoke(command, params);
      if (!result.ok) throw new MemoryRequestFailed(result.error);
      return result.value;
    },
    [coreReady],
  );
  const reloadVaults = useCallback(
    async (signal?: AbortSignal) => {
      if (!view.coreReady || activeView.current !== view || signal?.aborted) return;
      const generation = ++vaultGeneration.current;
      const current = () =>
        !signal?.aborted && activeView.current === view && generation === vaultGeneration.current;
      try {
        const read = () => call('memory.vaults.get', { workspace_id: view.workspaceId ?? null });
        // A cold index build can outlive the first read's budget. Rejoin it once for
        // this view only. Mutations and authorization failures must never be retried.
        const snapshot = await read().catch((cause: unknown) => {
          if (!current() || codeOf(failureOf(cause)) !== 'memory.timeout') throw cause;
          return read();
        });
        if (current()) setVaults({ view, snapshot });
      } catch (cause) {
        if (current())
          setVaults({ view, error: userMessage(failureOf(cause), '记忆状态读取失败，请刷新。') });
      }
    },
    [call, view],
  );
  const reloadSettings = useCallback(
    async (signal?: AbortSignal) => {
      if (!coreReady || signal?.aborted) return;
      const generation = ++settingsGeneration.current;
      const current = () => !signal?.aborted && generation === settingsGeneration.current;
      setSettingsError(undefined);
      try {
        const configuration = await call('memory.settings.get', {});
        if (current()) setSettings(configuration);
      } catch (cause) {
        if (current())
          setSettingsError(userMessage(failureOf(cause), '记忆设置读取失败，请刷新。'));
      }
    },
    [call, coreReady],
  );
  useEffect(() => {
    const pending = new AbortController();
    queueMicrotask(() => void reloadVaults(pending.signal));
    return () => pending.abort();
  }, [reloadVaults]);
  useEffect(() => {
    const pending = new AbortController();
    queueMicrotask(() => void reloadSettings(pending.signal));
    return () => pending.abort();
  }, [reloadSettings]);
  const reload = async () => {
    await Promise.all([reloadVaults(), reloadSettings()]);
  };
  const act = async <T>(
    work: () => Promise<T>,
    success?: string,
    failed: MemoryFailure = (cause) =>
      userMessage(failureOf(cause), '记忆操作未完成，请刷新查看。'),
    vaultView?: VaultView,
  ): Promise<T | undefined> => {
    const current = () => vaultView === undefined || activeView.current === vaultView;
    if (locked.current || !current()) return undefined;
    locked.current = true;
    setBusy(true);
    setNotice(undefined);
    try {
      const result = await work();
      if (!current()) return undefined;
      if (success) setNotice({ message: success, ...(vaultView && { view: vaultView }) });
      return result;
    } catch (cause) {
      if (current()) setNotice({ error: failed(cause), ...(vaultView && { view: vaultView }) });
      return undefined;
    } finally {
      locked.current = false;
      setBusy(false);
    }
  };
  const vaultAct = <T>(work: () => Promise<T>, success?: string, failed?: MemoryFailure) =>
    act(work, success, failed, view);
  const visible = vaults?.view === view ? vaults : undefined;
  const feedback = notice?.view === undefined || notice.view === view ? notice : undefined;
  return {
    snapshot: visible?.snapshot,
    settings,
    error: feedback?.error ?? visible?.error ?? settingsError,
    message: feedback?.message,
    busy,
    call,
    act,
    vaultAct,
    reload,
    reloadSettings,
    reloadVaults,
  };
}
