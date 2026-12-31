import type { ModelSettingsProjection, ProviderCatalogProjection } from '@aura/contracts/generated';
import { useEffect, useMemo, useSyncExternalStore } from 'react';

import type { ResultEnvelope } from '../../shared/aura-api';
import { useScopedModelProjection } from './model-projection-store';
import {
  catalogNotRefreshed,
  catalogNotRefreshedBy,
  catalogUnavailableText,
  FACTS_CHANGED,
  modelFailureText,
  settingsChanging,
  settingsNotReadLatest,
} from './provider-connection/model-failure-words';
// Core has already waited for that change; the settings are read again a little after it.
const CHANGING_REREAD_MS = 1_000;
const CHANGING_REREADS = 3;
let changingRereads = 0;
let changingReread: number | undefined;

interface ModelSettingsState {
  catalog: ProviderCatalogProjection | undefined;
  catalogError: string | undefined;
  error: string | undefined;
  loading: boolean;
  settings: ModelSettingsProjection | undefined;
  writeUnavailableReason: string | undefined;
}

let state: ModelSettingsState = {
  catalog: undefined,
  catalogError: undefined,
  error: undefined,
  loading: true,
  settings: undefined,
  writeUnavailableReason: undefined,
};
const listeners = new Set<() => void>();

const publish = (next: ModelSettingsState) => {
  state = next;
  for (const listener of listeners) listener();
};

const patchState = (patch: Partial<ModelSettingsState>) => publish({ ...state, ...patch });
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};
const getSnapshot = () => state;

const applySettingsResult = (settingsResult: ResultEnvelope<ModelSettingsProjection>) => {
  const changing = !settingsResult.ok && settingsResult.error.code === FACTS_CHANGED;
  if (!changing) {
    changingRereads = 0;
  } else if (changingReread === undefined && changingRereads < CHANGING_REREADS) {
    changingRereads += 1;
    changingReread = window.setTimeout(() => {
      changingReread = undefined;
      void refresh();
    }, CHANGING_REREAD_MS);
  }
  const rereading = changingReread !== undefined;
  const settingsPatch: Partial<ModelSettingsState> = settingsResult.ok
    ? {
        error: undefined,
        settings: settingsResult.value,
        writeUnavailableReason: undefined,
      }
    : state.settings === undefined
      ? {
          error: changing
            ? settingsChanging(false, rereading)
            : modelFailureText(settingsResult.error, true),
        }
      : {
          writeUnavailableReason: changing
            ? settingsChanging(true, rereading)
            : settingsNotReadLatest(settingsResult.error),
        };
  publish({
    ...state,
    ...settingsPatch,
    loading: false,
  });
};

const applyCatalogResult = (catalogResult: ResultEnvelope<ProviderCatalogProjection>) => {
  patchState(
    catalogResult.ok
      ? { catalog: catalogResult.value, catalogError: undefined }
      : { catalogError: catalogUnavailableText(undefined, catalogResult.error) },
  );
};

let settingsRead = 0;
let inFlightRefresh: Promise<void> | undefined;
const refresh = async () => {
  const read = ++settingsRead;
  if (changingReread !== undefined) window.clearTimeout(changingReread);
  changingReread = undefined;
  patchState({
    ...(state.settings === undefined ? { loading: true } : {}),
    error: undefined,
  });
  try {
    const result = await window.aura.v1.getModelSettings();
    if (read === settingsRead) applySettingsResult(result);
  } catch (error) {
    if (read !== settingsRead) return;
    publish({
      ...state,
      error: state.settings === undefined ? modelFailureText(error, true) : undefined,
      loading: false,
      writeUnavailableReason:
        state.settings === undefined ? state.writeUnavailableReason : settingsNotReadLatest(error),
    });
  }
};

export function hasCachedModelSettings(): boolean {
  return state.settings !== undefined;
}

/** Waits briefly for initial model settings before starting a cold screen-radial transition. */
export async function ensureModelSettingsReady(maxWaitMs = 140): Promise<void> {
  if (state.settings !== undefined) return;
  if (typeof window === 'undefined' || typeof window.aura?.v1?.getModelSettings !== 'function') {
    return;
  }
  const fetchPromise =
    inFlightRefresh ??
    (inFlightRefresh = refresh().finally(() => {
      inFlightRefresh = undefined;
    }));
  let timer: number | undefined;
  const timeoutPromise = new Promise<void>((resolve) => {
    timer = window.setTimeout(resolve, maxWaitMs);
  });
  try {
    await Promise.race([fetchPromise, timeoutPromise]);
  } finally {
    if (timer !== undefined) window.clearTimeout(timer);
  }
}

// A change to the local registry never invalidates the public provider catalog.
let catalogRead = 0;
const ensureCatalog = async () => {
  const read = ++catalogRead;
  try {
    const result = await window.aura.v1.ensureModelProviderCatalogFresh();
    if (read === catalogRead) applyCatalogResult(result);
  } catch (error) {
    if (read === catalogRead) patchState({ catalogError: catalogNotRefreshedBy(error) });
  }
};

/** Refreshes the models.dev catalog; what went wrong when it was not refreshed. */
const refreshCatalog = async (): Promise<{ code: string; message: string } | undefined> => {
  ++catalogRead;
  try {
    const result = await window.aura.v1.refreshModelProviderCatalog();
    patchState(
      result.ok
        ? { catalog: result.value, catalogError: undefined }
        : { catalogError: catalogUnavailableText(undefined, result.error) },
    );
    if (!result.ok)
      return { code: result.error.code, message: catalogNotRefreshedBy(result.error) };
    if (result.value.state === 'unavailable') {
      return {
        code: 'catalog.unavailable',
        message: catalogUnavailableText(result.value.last_error_code),
      };
    }
    return result.value.state === 'refresh_failed_with_lkg'
      ? {
          code: 'catalog.refresh_failed',
          message: catalogNotRefreshed(result.value.last_error_code),
        }
      : undefined;
  } catch (error) {
    patchState({ catalogError: catalogUnavailableText(undefined, error) });
    return { code: 'catalog.refresh_failed', message: catalogNotRefreshedBy(error) };
  }
};

export function useModelSettingsControl() {
  const current = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const settingsRoute = useMemo(
    () =>
      ({
        projection_kind: 'model_settings',
        projection_scope: { type: 'global' },
      }) as const,
    [],
  );
  const catalogRoute = useMemo(
    () =>
      ({
        projection_kind: 'provider_catalog',
        projection_scope: { type: 'global' },
      }) as const,
    [],
  );
  const settingsChange = useScopedModelProjection(settingsRoute);
  const catalogChange = useScopedModelProjection(catalogRoute);

  useEffect(() => {
    if (settingsChange === undefined) return;
    ++settingsRead;
    if (changingReread !== undefined) window.clearTimeout(changingReread);
    changingReread = undefined;
    changingRereads = 0;
    patchState({
      error: undefined,
      loading: false,
      settings: settingsChange.payload,
      writeUnavailableReason: undefined,
    });
  }, [settingsChange]);

  useEffect(() => {
    if (catalogChange === undefined) return;
    ++catalogRead;
    patchState({ catalog: catalogChange.payload, catalogError: undefined });
  }, [catalogChange]);

  // Install already-cached projections before starting the latest reads.
  useEffect(() => {
    void refresh();
    void ensureCatalog();
  }, []);

  return {
    ...current,
    refresh,
    refreshCatalog,
  };
}

export const resetModelSettingsStoreForTests = () => {
  ++settingsRead;
  ++catalogRead;
  inFlightRefresh = undefined;
  if (changingReread !== undefined) window.clearTimeout(changingReread);
  changingReread = undefined;
  changingRereads = 0;
  state = {
    catalog: undefined,
    catalogError: undefined,
    error: undefined,
    loading: true,
    settings: undefined,
    writeUnavailableReason: undefined,
  };
  listeners.clear();
};
