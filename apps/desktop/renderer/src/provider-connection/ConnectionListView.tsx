import { useSettingsLeave } from '../ui/setting-drafts';
import { AppIcon } from '../app-icons';
import type { ModelActions } from '../model-settings/useModelActions';
import { endpointApiFormatLabel } from '../model-settings-types';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { SwitchRow } from '../ui/SettingRow';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { changedAt, connectionRoles } from './connection-roles';
import { credentialStatusLabel } from './credential-status';
import { ProviderUploadLimitRow } from './ProviderUploadLimitRow';
import type { ProviderConnection } from './useProviderConnection';

/** A provider's saved connections, and whether sub-agents may use all of its models. */
export function ConnectionListView({
  actions,
  connection,
}: {
  actions: ModelActions;
  connection: ProviderConnection;
}) {
  const { provider, settings, busy, addConnectionButtonRef, writesDisabled } = connection;
  const leave = useSettingsLeave();
  const beginEditing: ProviderConnection['beginEditing'] = (endpoint) =>
    leave(() => {
      connection.beginEditing(endpoint);
    });
  const roles = connectionRoles(provider.localProvider?.default_endpoint_id, provider.endpoints);
  const locked = busy || writesDisabled;
  return (
    <>
      <GroupName count={provider.endpoints.length} name="连接">
        <Stone
          disabled={writesDisabled}
          label="添加连接"
          ref={addConnectionButtonRef}
          onClick={() => beginEditing()}
        >
          <AppIcon name="plus" />
        </Stone>
      </GroupName>
      {provider.endpoints.length ? (
        <Items label="连接">
          {provider.endpoints.map((endpoint) => {
            const own = (item: { endpoint_id: string; slot_name: string }) =>
              item.endpoint_id === endpoint.id && item.slot_name === 'api-key';
            const credential = settings.active_credentials.find(own);
            const role = roles.get(endpoint.id);
            const name = endpoint.display_name;
            const usable = endpoint.auth_scheme === 'none' || credential?.state === 'configured';
            const key = credentialStatusLabel(
              endpoint,
              credential,
              settings.dormant_credentials.find(own),
            );
            return (
              <Item
                key={endpoint.id}
                about={`${endpointApiFormatLabel(endpoint.api_format)}，${key}，修改于 ${changedAt(endpoint.updated_at)}`}
                actions={
                  <>
                    {role?.kind === 'backup' ? (
                      <Stone
                        disabled={locked}
                        label={`将 ${name} 设为默认`}
                        tip="设为默认"
                        onClick={() => void connection.setConnections(endpoint.id, [])}
                      >
                        <AppIcon name="bookmark" />
                      </Stone>
                    ) : null}
                    <Stone
                      label={`编辑 ${name}`}
                      tip="编辑连接"
                      onClick={() => beginEditing(endpoint)}
                    >
                      <ToolIcon name="pencil" />
                    </Stone>
                  </>
                }
                code={usable}
                lead={
                  <i
                    aria-hidden="true"
                    className="state-dot"
                    data-tone={usable ? 'ready' : 'warning'}
                  />
                }
                name={name}
                tags={
                  role === undefined ? null : (
                    <b className="tag">{role.kind === 'default' ? '默认' : `备用 ${role.place}`}</b>
                  )
                }
                value={usable ? endpoint.base_url.replace(/^https?:\/\//u, '') : key}
              />
            );
          })}
        </Items>
      ) : (
        <p>还没有连接</p>
      )}
      {provider.models.length ? (
        <SwitchRow
          checked={provider.models.every((model) => model.available_for_subagents)}
          disabled={locked || actions.busyAction !== undefined}
          hint="新开的子 Agent 可以选用这个提供商的每个模型"
          name="子 Agent 可用全部模型"
          onChange={() => void actions.toggleProviderSubagents(provider)}
        />
      ) : null}
      <ProviderUploadLimitRow key={provider.id} connection={connection} />
    </>
  );
}
