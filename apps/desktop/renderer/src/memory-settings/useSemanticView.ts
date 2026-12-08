import { useEffect, useRef, useState } from 'react';
import type {
  MemoryEmbeddingChoices,
  MemoryLocalEmbeddingStatus,
  MemoryScope,
  MemoryVectorCoverage,
  WorkspaceId,
} from '@aura/contracts/generated';
import type {
  MemoryMainCommand,
  MemoryMainParams,
  MemoryMainResult,
} from '../../../shared/memory-api';
import { userMessage } from '../agent-session/user-message';
import { failureOf } from './memory-words';

export type MemoryCall = <C extends MemoryMainCommand>(
  command: C,
  params: MemoryMainParams[C],
) => Promise<MemoryMainResult[C]>;

type CoverageView = { value: MemoryVectorCoverage } | { error: string };

export function localInstallBusy(state: MemoryLocalEmbeddingStatus['state'] | undefined) {
  return state === 'downloading' || state === 'verifying';
}

export function useSemanticView(
  call: MemoryCall,
  workspaceId: WorkspaceId | undefined,
  hasGlobal: boolean,
  hasProject: boolean,
  enabled: boolean,
) {
  const [choices, setChoices] = useState<MemoryEmbeddingChoices>();
  const [choiceError, setChoiceError] = useState<string>();
  const [local, setLocal] = useState<MemoryLocalEmbeddingStatus>();
  const [localError, setLocalError] = useState<string>();
  const [coverage, setCoverage] = useState<Partial<Record<MemoryScope, CoverageView>>>({});
  const [reload, setReload] = useState(0);
  const localGeneration = useRef(0);
  const coverageGeneration = useRef(0);
  const watchInstall = localInstallBusy(local?.state);

  useEffect(() => {
    let disposed = false;
    void call('memory.semantic.models', {}).then(
      (value) => {
        if (disposed) return;
        setChoices(value);
        setChoiceError(undefined);
      },
      (cause: unknown) => {
        if (!disposed)
          setChoiceError(userMessage(failureOf(cause), '嵌入模型目录读取失败，请刷新后重试。'));
      },
    );
    return () => {
      disposed = true;
    };
  }, [call, reload]);

  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function pull() {
      const localRevision = localGeneration.current;
      const vectorRevision = coverageGeneration.current;
      const current = call('memory.semantic.local.status', {}).then(
        (value) => {
          if (disposed || localRevision !== localGeneration.current) return;
          setLocal(value);
          setLocalError(undefined);
        },
        (cause: unknown) => {
          if (disposed || localRevision !== localGeneration.current) return;
          setLocalError(userMessage(failureOf(cause), '本地模型状态读取失败，请刷新后重试。'));
        },
      );
      const targets: [MemoryScope, WorkspaceId | null][] = [];
      if (hasGlobal) targets.push(['global', null]);
      if (hasProject && workspaceId) targets.push(['project', workspaceId]);
      const vectors = targets.map(async ([scope, workspace_id]) => {
        const result = await call('memory.vault.vectors.get', { scope, workspace_id }).then(
          (value): CoverageView => ({ value }),
          (cause: unknown): CoverageView => ({
            error: userMessage(failureOf(cause), '向量覆盖状态读取失败，请刷新后重试。'),
          }),
        );
        if (!disposed && vectorRevision === coverageGeneration.current)
          setCoverage((previous) => ({ ...previous, [scope]: result }));
      });
      await Promise.all([current, ...vectors]);
      if (!disposed && (enabled || watchInstall)) timer = setTimeout(() => void pull(), 1500);
    }
    void pull();
    return () => {
      disposed = true;
      clearTimeout(timer);
    };
  }, [call, enabled, hasGlobal, hasProject, reload, watchInstall, workspaceId]);

  return {
    choices,
    choiceError,
    local,
    localError,
    coverage,
    refresh: () => setReload((value) => value + 1),
    updateLocal: (value: MemoryLocalEmbeddingStatus) => {
      localGeneration.current++;
      setLocal(value);
      setLocalError(undefined);
    },
    updateCoverage: (scope: MemoryScope, value: MemoryVectorCoverage) => {
      coverageGeneration.current++;
      setCoverage((previous) => ({ ...previous, [scope]: { value } }));
    },
  };
}
