import { useEffect, useMemo, useRef, useState } from 'react';
import { userMessage } from './agent-session/user-message';
import { AppIcon } from './app-icons';
import { CatalogModelDialog } from './CatalogModelDialog';
import { CustomProviderDialog } from './CustomProviderDialog';
import { ModelProfileDialog } from './ModelProfileDialog';
import './model-settings/model-settings.css';
import { ModelList } from './model-settings/ModelList';
import { buildProviderViews } from './model-settings/provider-views';
import { OwnProviders, ProviderDirectory } from './model-settings/ProviderCards';
import { useModelActions } from './model-settings/useModelActions';
import { useModelSettingsControl } from './model-settings-store';
import type { ProviderCatalogItem, ProviderConfigurationView } from './model-settings-types';
import { NetworkProxySection } from './network-proxy/NetworkProxySection';
import type { NotificationInput } from './notification-center-store';
import { catalogUnavailableText } from './provider-connection/model-failure-words';
import { ProviderConnectionDialog } from './ProviderConnectionDialog';
import { useSettingsDisplayPreferences } from './settings-display-preferences';
import { PageAlert, SettingsPage } from './ui/SettingsPage';
import { Stone } from './ui/Stone';

interface ModelSettingsProps {
  onNotify: (notification: NotificationInput) => void;
  /** Withdraws this page's "model settings unavailable" notice once they are available again. */
  onWithdrawNotice?: (prefix: string) => void;
}

/** 设置 → 模型: the providers, the chosen one's models, the catalog of the rest, and the proxy. */
export function ModelSettings({ onNotify, onWithdrawNotice }: ModelSettingsProps) {
  const modelControl = useModelSettingsControl();
  const { settings, catalog, writeUnavailableReason } = modelControl;
  const [display, saveDisplay] = useSettingsDisplayPreferences();
  const [dialogProviderId, setDialogProviderId] = useState<string>();
  const [addingProvider, setAddingProvider] = useState(false);
  const [browsing, setBrowsing] = useState<string>();
  const [profileDialog, setProfileDialog] = useState<{ endpointId: string; profileId?: string }>();
  const [catalogRefreshing, setCatalogRefreshing] = useState(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const actions = useModelActions(modelControl, onNotify);
  const providers = useMemo(() => buildProviderViews(settings, catalog), [catalog, settings]);
  const own = providers.filter((provider) => provider.localProvider !== undefined);
  const selected = own.find((provider) => provider.id === display.modelProviderId) ?? own[0];
  const connectionOf = (provider: ProviderConfigurationView) =>
    provider.endpoints.find(
      (endpoint) => endpoint.id === display.modelConnectionByProvider[provider.id],
    ) ?? provider.endpoints[0];
  const endpoint = selected && connectionOf(selected);
  const dialogProvider = providers.find((provider) => provider.id === dialogProviderId);
  const browsed = providers.find((provider) => provider.id === browsing);

  useEffect(() => {
    if (modelControl.error === undefined) {
      onWithdrawNotice?.('model-settings:');
      return;
    }
    onNotify({
      dedupeKey: `model-settings:${modelControl.error}`,
      message: userMessage(modelControl.error, '模型配置暂不可用，请检查设置与连接。'),
      title: '模型配置不可用',
      tone: 'danger',
    });
  }, [modelControl.error, onNotify, onWithdrawNotice]);

  const refreshCatalog = async () => {
    if (catalogRefreshing) return;
    setCatalogRefreshing(true);
    const failure = await modelControl.refreshCatalog();
    setCatalogRefreshing(false);
    if (failure !== undefined)
      onNotify({
        dedupeKey: `models.dev 目录未刷新:${failure.code}`,
        message: failure.message,
        title: 'models.dev 目录未刷新',
        tone: 'danger',
      });
  };
  const open = (provider: ProviderCatalogItem) => {
    saveDisplay({ modelProviderId: provider.id });
    setDialogProviderId(provider.id);
  };

  if (settings === undefined) {
    return (
      <SettingsPage title="模型">
        {modelControl.loading ? (
          <p className="page-note" role="status">
            正在读取模型配置…
          </p>
        ) : (
          <PageAlert>
            {userMessage(modelControl.error, '模型配置暂未取得，请检查设置与连接。')}
            <button className="button" type="button" onClick={() => void modelControl.refresh()}>
              重试
            </button>
          </PageAlert>
        )}
      </SettingsPage>
    );
  }

  const catalogBusy =
    catalogRefreshing ||
    catalog?.state === 'refreshing_with_lkg' ||
    catalog?.state === 'loading_without_cache';
  const editedEndpoint = profileDialog && settings.registry.endpoints[profileDialog.endpointId];
  const editedId = profileDialog?.profileId;
  const edited = editedId === undefined ? undefined : settings.registry.models[editedId];
  return (
    <SettingsPage
      title="模型"
      actions={
        <Stone
          busy={catalogBusy}
          label="刷新 models.dev 目录"
          side="below"
          tip="刷新目录"
          onClick={() => void refreshCatalog()}
        >
          <AppIcon name="refresh" />
        </Stone>
      }
    >
      {writeUnavailableReason === undefined ? null : (
        <p className="page-note" role="status">
          {writeUnavailableReason}
        </p>
      )}
      <OwnProviders
        addUnavailable={writeUnavailableReason}
        providers={own}
        selectedId={selected?.id}
        onAdd={() => setAddingProvider(true)}
        onSelect={(provider) => saveDisplay({ modelProviderId: provider.id })}
      />
      {selected === undefined ? null : (
        <ModelList
          key={selected.id}
          actions={actions}
          display={display}
          endpoint={endpoint}
          headingRef={headingRef}
          provider={selected}
          settings={settings}
          writeUnavailableReason={writeUnavailableReason}
          onAdd={() => {
            if (endpoint) setProfileDialog({ endpointId: endpoint.id });
          }}
          onBrowse={() => setBrowsing(selected.id)}
          onConfigure={() => setDialogProviderId(selected.id)}
          onDisplay={saveDisplay}
          onEdit={(profileId) => {
            if (endpoint) setProfileDialog({ endpointId: endpoint.id, profileId });
          }}
          onNotify={onNotify}
        />
      )}
      <ProviderDirectory
        providers={providers.filter((provider) => provider.localProvider === undefined)}
        unavailable={
          catalog === undefined
            ? modelControl.catalogError
            : catalog.state === 'unavailable'
              ? catalogUnavailableText(catalog.last_error_code)
              : undefined
        }
        onOpen={open}
      />
      <NetworkProxySection />

      {dialogProvider === undefined ? null : (
        <ProviderConnectionDialog
          actions={actions}
          provider={dialogProvider}
          settings={settings}
          writeUnavailableReason={writeUnavailableReason}
          onBrowseCatalog={() => setBrowsing(dialogProvider.id)}
          onClose={() => setDialogProviderId(undefined)}
          onNotify={onNotify}
          onSaved={modelControl.refresh}
        />
      )}
      {addingProvider ? (
        <CustomProviderDialog
          expectedRevision={settings.models_revision}
          writeUnavailableReason={writeUnavailableReason}
          onClose={() => setAddingProvider(false)}
          onNotify={onNotify}
          onSaved={modelControl.refresh}
        />
      ) : null}
      {browsed?.catalogProviderId === undefined ? null : (
        <CatalogModelDialog
          catalogProviderId={browsed.catalogProviderId}
          endpoints={browsed.endpoints}
          initialEndpointId={connectionOf(browsed)?.id ?? ''}
          settings={settings}
          writeUnavailableReason={writeUnavailableReason}
          onClose={() => setBrowsing(undefined)}
          onNotify={onNotify}
          onSaved={modelControl.refresh}
        />
      )}
      {editedEndpoint === undefined || (editedId !== undefined && edited === undefined) ? null : (
        <ModelProfileDialog
          actions={actions}
          endpoint={editedEndpoint}
          fallbackFocusRef={headingRef}
          profile={edited}
          settings={settings}
          writeUnavailableReason={writeUnavailableReason}
          onClose={() => setProfileDialog(undefined)}
          onNotify={onNotify}
          onSaved={modelControl.refresh}
        />
      )}
    </SettingsPage>
  );
}
