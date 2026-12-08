import type {
  ModelEndpointConfig,
  ModelSettingsProjection,
  ProviderCatalogModelPage,
  ProviderCatalogModelView,
} from '@aura/contracts/generated';
import { useCallback, useEffect, useState } from 'react';

import { AppIcon } from './app-icons';
import type { NotificationInput } from './notification-center-store';
import { byModelVariants, modelTarget } from './provider-connection/model-routes';
import { catalogPageFailure, modelFailureText } from './provider-connection/model-failure-words';
import { Item, Items } from './ui/Items';
import { SmallDialog } from './ui/SmallDialog';
import { Stone } from './ui/Stone';

interface CatalogModelDialogProps {
  catalogProviderId: string;
  endpoints: readonly ModelEndpointConfig[];
  initialEndpointId: string;
  onClose: () => void;
  onNotify: (notification: NotificationInput) => void;
  onSaved: () => Promise<void>;
  settings: ModelSettingsProjection;
  writeUnavailableReason?: string | undefined;
}

export function CatalogModelDialog({
  catalogProviderId,
  endpoints,
  initialEndpointId,
  onClose,
  onNotify,
  onSaved,
  settings,
  writeUnavailableReason,
}: CatalogModelDialogProps) {
  const [queryDraft, setQueryDraft] = useState('');
  const [query, setQuery] = useState('');
  const [selectedEndpointId, setSelectedEndpointId] = useState(() =>
    endpoints.some((endpoint) => endpoint.id === initialEndpointId)
      ? initialEndpointId
      : (endpoints[0]?.id ?? ''),
  );
  const endpointId = endpoints.some((endpoint) => endpoint.id === selectedEndpointId)
    ? selectedEndpointId
    : (endpoints[0]?.id ?? '');
  const [page, setPage] = useState<ProviderCatalogModelPage>();
  const [models, setModels] = useState<ProviderCatalogModelView[]>([]);
  const [loading, setLoading] = useState(true);
  const [creatingModelId, setCreatingModelId] = useState<string>();
  const [error, setError] = useState<string>();
  // A Provider whose models each go by their own route: a model goes to its route's connection.
  const routeVariants = byModelVariants(page?.provider.connection_defaults);
  const byModel = routeVariants.length > 0;
  const rowTarget = (view: ProviderCatalogModelView) =>
    byModel ? modelTarget(view.route, routeVariants, endpoints) : undefined;
  const rowEndpointId = (view: ProviderCatalogModelView): string => {
    if (!byModel) return endpointId;
    const target = rowTarget(view);
    return target?.kind === 'endpoint' ? target.endpoint.id : '';
  };
  // There, a model already on any of the Provider's connections is added, whatever that
  // connection's route: one added before its route was known stays where it is.
  const rowAddedTo = (view: ProviderCatalogModelView): ModelEndpointConfig | undefined => {
    const id = view.model.catalog_model_id;
    const targetId = rowEndpointId(view);
    return endpoints.find(
      (item) => (byModel || item.id === targetId) && modelAlreadyAdded(settings, item.id, id),
    );
  };

  const loadPage = useCallback(
    async (afterModelId: string | undefined, expectedCatalogRevision: string | null) => {
      setLoading(true);
      setError(undefined);
      const result = await window.aura.v1.getModelCatalogProvider({
        after_model_id: afterModelId ?? null,
        catalog_provider_id: catalogProviderId,
        expected_catalog_revision: expectedCatalogRevision,
        limit: 50,
        query: query === '' ? null : query,
      });
      setLoading(false);
      if (!result.ok) {
        setError(catalogPageFailure(result.error));
        return;
      }
      setPage(result.value);
      setModels((current) =>
        afterModelId === undefined ? result.value.models : [...current, ...result.value.models],
      );
    },
    [catalogProviderId, query],
  );

  useEffect(() => {
    let active = true;
    void window.aura.v1
      .getModelCatalogProvider({
        after_model_id: null,
        catalog_provider_id: catalogProviderId,
        expected_catalog_revision: null,
        limit: 50,
        query: query === '' ? null : query,
      })
      .then((result) => {
        if (!active) return;
        setLoading(false);
        if (!result.ok) {
          setError(catalogPageFailure(result.error));
          return;
        }
        setPage(result.value);
        setModels(result.value.models);
      });
    return () => {
      active = false;
    };
  }, [catalogProviderId, query]);

  const createFromCatalog = async (view: ProviderCatalogModelView) => {
    const targetId = rowEndpointId(view);
    const endpoint = endpoints.find((item) => item.id === targetId);
    if (
      endpoint === undefined ||
      page === undefined ||
      creatingModelId !== undefined ||
      writeUnavailableReason !== undefined ||
      rowAddedTo(view) !== undefined
    ) {
      return;
    }
    setCreatingModelId(view.model.catalog_model_id);
    const result = await window.aura.v1.createModelProfileFromCatalog({
      catalog_model_id: view.model.catalog_model_id,
      catalog_provider_id: catalogProviderId,
      endpoint_id: endpoint.id,
      expected_catalog_object_hash: view.catalog_object_hash,
      expected_catalog_revision: page.catalog_revision,
      expected_endpoint_revision: endpoint.revision,
      expected_models_revision: settings.models_revision,
    });
    setCreatingModelId(undefined);
    if (!result.ok) {
      notifyFailure(onNotify, '目录模型未添加', result.error);
      return;
    }
    await onSaved();
    onNotify({
      dedupeKey: `catalog-model-created:${result.value.value.id}`,
      message: `${result.value.value.display_name} 已按 models.dev 的资料添加。`,
      title: '目录模型已添加',
      tone: 'success',
    });
  };

  const rowAction = (view: ProviderCatalogModelView): RowAction => {
    const target = rowTarget(view);
    const addedTo = rowAddedTo(view);
    if (addedTo !== undefined)
      return {
        can: 'none',
        state: '已添加',
        ...(byModel ? { connection: addedTo.display_name } : {}),
      };
    if (endpoints.length === 0) return { can: 'view' };
    if (target?.kind === 'unsupported') return { can: 'none', state: '不支持' };
    if (target?.kind === 'unconnected')
      return { can: 'none', state: '未连接', connection: target.variant.display_name };
    return {
      can: 'add',
      ...(target?.kind === 'endpoint' ? { connection: target.endpoint.display_name } : {}),
    };
  };
  const search = () => {
    setPage(undefined);
    setModels([]);
    if (queryDraft === query) {
      void loadPage(undefined, null);
    } else {
      setLoading(true);
      setError(undefined);
      setQuery(queryDraft);
    }
  };
  const next = page?.next_model_id ?? undefined;

  return (
    <SmallDialog
      className="model-dialog catalog-dialog"
      named
      title={`${page?.provider.display_name ?? catalogProviderId} 模型目录`}
      onClose={onClose}
    >
      <form
        className="setting-row"
        onSubmit={(event) => {
          event.preventDefault();
          search();
        }}
      >
        <input
          aria-label="搜索目录模型"
          className="line-field"
          placeholder="按模型 ID 或名称搜索"
          type="search"
          value={queryDraft}
          onChange={(event) => setQueryDraft(event.target.value)}
        />
        <Stone disabled={loading} label="搜索" submit>
          <AppIcon name="search" />
        </Stone>
        {endpoints.length > 1 && !byModel ? (
          <select
            aria-label="添加到连接"
            className="small-field"
            value={endpointId}
            onChange={(event) => setSelectedEndpointId(event.target.value)}
          >
            {endpoints.map((endpoint) => (
              <option key={endpoint.id} value={endpoint.id}>
                {endpoint.display_name}
              </option>
            ))}
          </select>
        ) : null}
      </form>
      {endpoints.length === 0 ? (
        <p role="note">只能查看；给这个提供商添加连接后才能添加模型。</p>
      ) : null}
      {error === undefined ? null : <p role="alert">{error}</p>}
      {writeUnavailableReason === undefined ? null : <p role="status">{writeUnavailableReason}</p>}
      {models.length ? (
        <Items label="目录模型">
          {models.map((view) => (
            <CatalogRow
              key={view.model.catalog_model_id}
              action={rowAction(view)}
              busy={creatingModelId === view.model.catalog_model_id}
              disabled={creatingModelId !== undefined || writeUnavailableReason !== undefined}
              reason={writeUnavailableReason}
              view={view}
              onAdd={() => void createFromCatalog(view)}
            />
          ))}
        </Items>
      ) : loading ? (
        <p role="status">正在读取目录…</p>
      ) : error === undefined ? (
        <p>没有符合的模型</p>
      ) : null}
      {next === undefined ? null : (
        <button
          className="more-row"
          disabled={loading}
          type="button"
          onClick={() => void loadPage(next, page?.catalog_revision ?? null)}
        >
          {loading ? '加载中…' : '加载更多'}
        </button>
      )}
    </SmallDialog>
  );
}

/** What can be done with a model of the catalog, and the connection it is on or would go to. */
type RowAction = { can: 'add' | 'view' | 'none'; state?: string; connection?: string };

function CatalogRow({
  action,
  busy,
  disabled,
  reason,
  view,
  onAdd,
}: {
  action: RowAction;
  busy: boolean;
  disabled: boolean;
  reason: string | undefined;
  view: ProviderCatalogModelView;
  onAdd: () => void;
}) {
  const { model } = view;
  return (
    <Item
      about={[model.catalog_model_id, model.description].filter(Boolean).join('\n')}
      actions={
        action.can === 'add' ? (
          <Stone
            busy={busy}
            disabled={disabled}
            label={`添加 ${model.display_name}`}
            tip={reason ?? (busy ? '添加中…' : '添加')}
            onClick={onAdd}
          >
            <AppIcon name="plus" />
          </Stone>
        ) : null
      }
      name={model.display_name}
      tags={
        <>
          {action.connection ? <span className="setting-value">{action.connection}</span> : null}
          {action.state ? <b className="tag">{action.state}</b> : null}
        </>
      }
      value={[
        `${formatTokens(model.context_window_tokens)} 上下文`,
        `${formatTokens(model.output_limit_tokens)} 输出`,
      ].join('，')}
    />
  );
}

const formatTokens = (value: number | null | undefined): string =>
  value === null || value === undefined
    ? '未知'
    : new Intl.NumberFormat('zh-CN', { notation: 'compact', maximumFractionDigits: 1 }).format(
        value,
      );

const modelAlreadyAdded = (
  settings: ModelSettingsProjection,
  endpointId: string,
  providerModelName: string,
): boolean =>
  Object.values(settings.registry.models).some(
    (profile) =>
      profile !== undefined &&
      profile.endpoint_id === endpointId &&
      profile.provider_model_name === providerModelName,
  );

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
