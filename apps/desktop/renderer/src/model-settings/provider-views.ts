import type { ModelSettingsProjection, ProviderCatalogProjection } from '@aura/contracts/generated';
import { providerInitials, type ProviderConfigurationView } from '../model-settings-types';

/** Every provider: the ones added to Aura in their order, then the rest of the catalog. */
export function buildProviderViews(
  settings: ModelSettingsProjection | undefined,
  catalog: ProviderCatalogProjection | undefined,
): ProviderConfigurationView[] {
  if (settings === undefined) return [];
  const providers = new Map<string, ProviderConfigurationView>();
  const localProviders = Object.values(settings.registry.providers).filter(
    (provider): provider is NonNullable<typeof provider> => provider !== undefined,
  );
  const models = Object.values(settings.registry.models).filter(
    (model): model is NonNullable<typeof model> => model !== undefined,
  );

  for (const card of catalog?.cards ?? []) {
    const localProvider =
      (card.local_provider_id === null || card.local_provider_id === undefined
        ? undefined
        : settings.registry.providers[card.local_provider_id]) ??
      localProviders.find(
        (provider) =>
          provider.source.type === 'models_dev' &&
          provider.source.catalog_provider_id === card.catalog_provider_id,
      );
    const providerEndpoints =
      localProvider === undefined
        ? []
        : localProvider.endpoint_order.flatMap((endpointId) => {
            const endpoint = settings.registry.endpoints[endpointId];
            return endpoint === undefined ? [] : [endpoint];
          });
    const endpointIds = new Set(providerEndpoints.map((endpoint) => endpoint.id));
    providers.set(card.catalog_provider_id, {
      catalogModelCount: card.catalog_model_count,
      catalogProviderId: card.catalog_provider_id,
      configurationClass: card.configuration_class,
      ...(card.connection_defaults === null || card.connection_defaults === undefined
        ? {}
        : { connectionDefaults: card.connection_defaults }),
      configuredEndpointCount: providerEndpoints.length,
      endpoints: providerEndpoints,
      id: card.catalog_provider_id,
      initials: providerInitials(card.display_name),
      ...(card.icon_ref === null || card.icon_ref === undefined
        ? {}
        : {
            iconUrl: `aura://app/provider-icon/${card.icon_ref.artifact_id}/${card.icon_ref.content_hash.hex}.png`,
          }),
      localProvider,
      models: models.filter((model) => endpointIds.has(model.endpoint_id)),
      name: card.display_name,
      source: 'models.dev',
    });
  }

  for (const providerId of settings.registry.provider_order) {
    const provider = settings.registry.providers[providerId];
    if (provider === undefined) continue;
    const catalogId =
      provider.source.type === 'models_dev' ? provider.source.catalog_provider_id : undefined;
    if (catalogId !== undefined && providers.has(catalogId)) continue;
    const providerEndpoints = provider.endpoint_order.flatMap((endpointId) => {
      const endpoint = settings.registry.endpoints[endpointId];
      return endpoint === undefined ? [] : [endpoint];
    });
    const endpointIds = new Set(providerEndpoints.map((endpoint) => endpoint.id));
    providers.set(provider.id, {
      catalogModelCount: 0,
      ...(catalogId === undefined ? {} : { catalogProviderId: catalogId }),
      configurationClass: 'manual_configuration',
      configuredEndpointCount: providerEndpoints.length,
      endpoints: providerEndpoints,
      id: provider.id,
      initials: providerInitials(provider.display_name),
      localProvider: provider,
      models: models.filter((model) => endpointIds.has(model.endpoint_id)),
      name: provider.display_name,
      source: provider.source.type === 'models_dev' ? 'models.dev' : 'custom',
    });
  }

  const views = [...providers.values()];
  const localOrder = new Map(
    settings.registry.provider_order.map((providerId, index) => [providerId, index]),
  );
  const configured = views
    .filter((provider) => provider.localProvider !== undefined)
    .sort(
      (left, right) =>
        (localOrder.get(left.localProvider?.id ?? '') ?? Number.MAX_SAFE_INTEGER) -
        (localOrder.get(right.localProvider?.id ?? '') ?? Number.MAX_SAFE_INTEGER),
    );
  return [...configured, ...views.filter((provider) => provider.localProvider === undefined)];
}
