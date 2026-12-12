import { useConnectionDraft } from './provider-connection/useConnectionDraft';
import type { ProviderConnection } from './provider-connection/useProviderConnection';
import { useSettingsLeave } from './ui/setting-drafts';
import { AppIcon } from './app-icons';
import type { ModelActions } from './model-settings/useModelActions';
import { ConnectionListView } from './provider-connection/ConnectionListView';
import { EndpointEditorForm } from './provider-connection/EndpointEditorForm';
import {
  type ProviderConnectionDialogProps,
  useProviderConnection,
} from './provider-connection/useProviderConnection';
import { ToolIcon } from './tool-icon';
import { SmallDialog } from './ui/SmallDialog';
import { Stone } from './ui/Stone';
import { Ask } from './ui/Wipe';

/**
 * One provider: its name, which can be typed into, and its connections; one connection's fields
 * take their place while it is edited. A provider of the catalog is added here first.
 */
export function ProviderConnectionDialog({
  actions,
  ...props
}: ProviderConnectionDialogProps & { actions: ModelActions }) {
  const connection = useProviderConnection(props);
  const {
    provider,
    writeUnavailableReason,
    existingEndpoint,
    busy,
    dirty,
    discoveryMode,
    editorTarget,
    formId,
    pendingDeletion,
    setPendingDeletion,
    providerDisplayName,
    saveDisabledReason,
    writesDisabled,
  } = connection;
  const pending = useConnectionDraft(connection);
  const local = provider.localProvider;
  const locked = busy || writesDisabled;
  const editing = local !== undefined && editorTarget !== undefined;
  const models = editing
    ? provider.models.filter((model) => model.endpoint_id === existingEndpoint?.id).length
    : provider.models.length;
  // What the trash button deletes: the connection being edited, else the provider.
  const target = editing ? existingEndpoint?.display_name : local?.display_name;
  const trash =
    target === undefined ? null : (
      <Stone
        disabled={locked}
        label={`删除 ${target}`}
        side="below"
        tip={editing ? '删除连接' : '删除提供商'}
        tone="danger"
        onClick={() => setPendingDeletion(editing ? 'endpoint' : 'provider')}
      >
        <ToolIcon name="trash" />
      </Stone>
    );
  return (
    <SmallDialog
      locked={busy}
      editor={pending}
      ask={
        target === undefined ? undefined : (
          <Ask
            about={
              editing
                ? '永久删除这个连接和它的模型配置。'
                : '永久删除这个提供商和它的连接、模型配置。'
            }
            busy={busy}
            question={`删除 ${target}${models ? ` 和它的 ${models} 个模型` : ''}？`}
            yes="删除"
            onNo={() => setPendingDeletion(undefined)}
            onYes={() => void (editing ? connection.deleteEndpoint() : connection.deleteProvider())}
          />
        )
      }
      asking={pendingDeletion !== undefined}
      actions={
        editing ? (
          <>
            {existingEndpoint === undefined ? null : (
              <Stone
                disabled={dirty || locked || discoveryMode === 'disabled'}
                label="获取模型"
                side="below"
                tip={writeUnavailableReason ?? (dirty ? '保存后再获取模型' : '获取模型')}
                onClick={() => void connection.discoverModels()}
              >
                <AppIcon name="import" />
              </Stone>
            )}
            {trash}
            <Stone
              busy={busy}
              disabled={locked || (existingEndpoint !== undefined && !dirty)}
              form={formId}
              label="保存连接"
              side="below"
              submit
              tip={busy ? '保存中…' : saveDisabledReason}
              tone="ink"
            >
              <AppIcon name="check" />
            </Stone>
          </>
        ) : local === undefined ? (
          provider.catalogProviderId === undefined ? null : (
            <Stone label="浏览模型列表" side="below" onClick={connection.onBrowseCatalog}>
              <AppIcon name="book" />
            </Stone>
          )
        ) : (
          <>
            {providerDisplayName.trim() === '' ||
            providerDisplayName === local.display_name ? null : (
              <Stone
                disabled={locked}
                label="保存名称"
                side="below"
                tone="ink"
                onClick={() => void connection.renameProvider()}
              >
                <AppIcon name="check" />
              </Stone>
            )}
            {trash}
          </>
        )
      }
      className="model-dialog"
      heading={
        editing ? (
          <>
            <ConnectionBack connection={connection} />
            {connection.allRoutesSelected ? (
              <strong className="dialog-name">{provider.name}</strong>
            ) : (
              <input
                {...connection.controlValidationProps('display_name')}
                aria-label="连接名称"
                form={formId}
                placeholder="连接名称"
                type="text"
                value={connection.connectionName}
                onChange={(event) => {
                  connection.clearServerFieldError('display_name');
                  connection.setConnectionName(event.target.value);
                }}
              />
            )}
          </>
        ) : local === undefined ? undefined : (
          <input
            aria-label="提供商名称"
            className="line-field"
            type="text"
            value={providerDisplayName}
            onChange={(event) =>
              connection.setProviderDisplayNameDraft({
                providerId: provider.id,
                value: event.target.value,
              })
            }
            onKeyDown={(event) => {
              if (event.key === 'Enter') void connection.renameProvider();
            }}
          />
        )
      }
      named
      title={provider.name}
      onClose={connection.close}
    >
      {writeUnavailableReason === undefined ? null : <p role="status">{writeUnavailableReason}</p>}
      {editing ? (
        <EndpointEditorForm connection={connection} />
      ) : local === undefined ? (
        <div className="setting-row">
          <span className="setting-row-name">
            {provider.configurationClass === 'catalog_information_only'
              ? '仅提供目录信息，还不能创建连接'
              : `目录里有 ${provider.catalogModelCount} 个模型`}
          </span>
          <button
            className="button is-primary"
            disabled={locked || provider.configurationClass === 'catalog_information_only'}
            type="button"
            onClick={() => void connection.addCatalogProvider()}
          >
            {busy ? '添加中…' : '添加此提供商'}
          </button>
        </div>
      ) : (
        <ConnectionListView actions={actions} connection={connection} />
      )}
    </SmallDialog>
  );
}
function ConnectionBack({ connection: c }: { connection: ProviderConnection }) {
  const leave = useSettingsLeave();
  return (
    <Stone
      disabled={c.busy}
      label="返回连接列表"
      side="below"
      onClick={() =>
        leave(() => {
          c.secretInputRef.current?.clear();
          c.setEditorTarget(undefined);
        })
      }
    >
      <AppIcon name="arrow-left" />
    </Stone>
  );
}
