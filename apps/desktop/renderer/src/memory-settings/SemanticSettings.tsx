import { usePendingSetting } from '../ui/setting-drafts';
import { useState } from 'react';
import type {
  MemoryScope,
  MemorySemanticMode,
  MemorySettingsSnapshot,
  MemoryVaultStatus,
  WorkspaceId,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { Segmented } from '../ui/Segmented';
import { Stone } from '../ui/Stone';
import { Wipe } from '../ui/Wipe';
import { LocalSemanticModel } from './LocalSemanticModel';
import { OnlineSemanticModel } from './OnlineSemanticModel';
import { SemanticCoverage } from './SemanticCoverage';
import { localInstallBusy, useSemanticView, type MemoryCall } from './useSemanticView';
import { MEMORY_FAILURE } from './memory-words';
import type { useMemory } from './useMemory';
import './semantic-settings.css';

const MODES = [
  ['off', '关闭'],
  ['local', '本地'],
  ['online', '在线'],
] as const satisfies readonly (readonly [MemorySemanticMode, string])[];

interface Choice {
  readonly mode: MemorySemanticMode;
  readonly profileId: string;
  readonly dimensions: string;
}

/** How memories are compared by meaning: the model, and how many notes it has covered. */
export function SemanticSettings({
  snapshot,
  vaults,
  workspaceId,
  call,
  act,
  busy,
  reload,
  save,
}: {
  snapshot: MemorySettingsSnapshot;
  vaults: readonly MemoryVaultStatus[];
  workspaceId: WorkspaceId | undefined;
  call: MemoryCall;
  act: ReturnType<typeof useMemory>['act'];
  busy: boolean;
  reload: () => Promise<void>;
  save: (settings: MemorySettingsSnapshot['settings']) => Promise<boolean>;
}) {
  const savedMode = snapshot.settings.semantic_mode ?? 'off';
  const savedModel = snapshot.settings.semantic_online_model;
  // What is chosen but not saved yet; changing the model recalculates every note.
  const [draft, setDraft] = useState<Choice>();
  const choice = draft ?? {
    mode: savedMode,
    profileId: savedModel?.profile_id ?? '',
    dimensions: savedModel ? String(savedModel.dimensions) : '',
  };
  const { mode, profileId, dimensions } = choice;
  const choose = (change: Partial<Choice>) => setDraft({ ...choice, ...change });
  const hasGlobal = vaults.some((vault) => vault.scope === 'global' && vault.exists);
  const hasProject = vaults.some((vault) => vault.scope === 'project' && vault.exists);
  const view = useSemanticView(call, workspaceId, hasGlobal, hasProject, savedMode !== 'off');
  const online = view.choices?.online?.find((item) => item.profile_id === profileId);
  const size = Number(dimensions);
  const onlineValid = online && Number.isInteger(size) && size >= 1 && size <= 4096;
  const changed =
    mode !== savedMode ||
    (mode === 'online' &&
      (profileId !== savedModel?.profile_id ||
        (online !== undefined && online.binding.hex !== savedModel?.binding.hex) ||
        size !== savedModel?.dimensions));
  const usable = !busy && snapshot.revision != null;
  const local =
    view.choices?.local?.find((item) => item.id === view.local?.model_id) ??
    view.choices?.local?.[0];
  const scopes: MemoryScope[] = [];
  if (hasGlobal) scopes.push('global');
  if (hasProject) scopes.push('project');
  const apply = async () => {
    const saved = await save({
      ...snapshot.settings,
      semantic_mode: mode,
      ...(mode === 'online' && onlineValid
        ? {
            semantic_online_model: {
              profile_id: online.profile_id,
              binding: online.binding,
              dimensions: size,
            },
          }
        : {}),
    });
    if (saved) setDraft(undefined);
    return saved;
  };
  usePendingSetting({
    name: '语义关联',
    dirty: changed && !!draft,
    busy,
    blocked: !usable || (mode === 'online' && !onlineValid) ? '请先检查语义模型配置。' : undefined,
    save: apply,
  });
  const localAct = async (
    command: 'memory.semantic.local.cancel' | 'memory.semantic.retry',
    failed: (typeof MEMORY_FAILURE)[keyof typeof MEMORY_FAILURE],
  ) => {
    const result = await act(() => call(command, {}), undefined, failed);
    if (result) view.updateLocal(result);
  };

  return (
    <section className="memory-semantic" aria-label="语义关联">
      <div className="memory-semantic-mode" data-changed={changed ? '' : undefined}>
        <Wipe
          over={changed}
          other={
            <span className="setting-value">{mode === 'off' ? '改用字面检索' : '将重算向量'}</span>
          }
        >
          语义关联
        </Wipe>
        <Segmented
          label="语义关联"
          value={mode}
          options={MODES}
          disabled={snapshot.revision == null}
          onChange={(next) => choose({ mode: next })}
        />
        <span className="memory-semantic-save">
          <Stone
            label="保存语义关联"
            tip="保存"
            side="below"
            tone="ink"
            disabled={!usable || !changed || (mode === 'online' && !onlineValid)}
            onClick={() => void apply()}
          >
            <AppIcon name="check" />
          </Stone>
        </span>
      </div>
      {view.choiceError ? (
        <p role="alert">
          {view.choiceError}
          <button type="button" className="button is-small" onClick={view.refresh}>
            重试
          </button>
        </p>
      ) : null}
      {mode === 'online' ? (
        <OnlineSemanticModel
          models={view.choices?.online ?? []}
          loading={!view.choices && !view.choiceError}
          selected={online}
          dimensions={dimensions}
          busy={!usable}
          select={(id) => {
            const defaults = view.choices?.online.find(
              (item) => item.profile_id === id,
            )?.calibrated_dimensions;
            choose({
              profileId: id,
              dimensions:
                id === savedModel?.profile_id
                  ? String(savedModel.dimensions)
                  : defaults?.length === 1
                    ? String(defaults[0])
                    : '',
            });
          }}
          changeDimensions={(value) => choose({ dimensions: value })}
        />
      ) : null}
      {mode === 'local' || localInstallBusy(view.local?.state) ? (
        <LocalSemanticModel
          model={local}
          loading={!view.choices && !view.choiceError}
          status={view.local}
          error={view.localError}
          busy={busy}
          enabled={savedMode === 'local'}
          onInstall={(model_id) =>
            void act(
              () => call('memory.semantic.local.install', { model_id }),
              undefined,
              MEMORY_FAILURE.installModel,
            ).then((result) => {
              if (result) view.updateLocal(result);
            })
          }
          onCancel={() => void localAct('memory.semantic.local.cancel', MEMORY_FAILURE.cancelModel)}
          onRetry={() => void localAct('memory.semantic.retry', MEMORY_FAILURE.retrySemantic)}
          onUninstall={async () => {
            const result = await act(
              () => call('memory.semantic.local.uninstall', {}),
              '本地模型已卸载',
              MEMORY_FAILURE.uninstallModel,
            );
            if (!result) return false;
            view.updateLocal(result);
            await reload();
            return true;
          }}
        />
      ) : null}
      {scopes.map((scope) => {
        const row = view.coverage[scope];
        return (
          <SemanticCoverage
            key={scope}
            scope={scope}
            value={row && 'value' in row ? row.value : undefined}
            error={row && 'error' in row ? row.error : undefined}
            local={savedMode === 'local'}
            busy={busy || savedMode === 'off'}
            rebuild={async () => {
              const result = await act(
                () =>
                  call('memory.vault.vectors.rebuild', {
                    scope,
                    workspace_id: scope === 'project' ? (workspaceId ?? null) : null,
                  }),
                undefined,
                MEMORY_FAILURE.rebuildVectors,
              );
              if (!result) return false;
              view.updateCoverage(scope, result);
              return true;
            }}
          />
        );
      })}
    </section>
  );
}
