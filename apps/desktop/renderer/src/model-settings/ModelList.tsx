import type { ModelSettingsProjection } from '@aura/contracts/generated';
import { useState, type RefObject } from 'react';
import { AppIcon } from '../app-icons';
import { isProfileReady, modelNameOrder, profileMatches } from '../model-profile-status';
import type { ProviderConfigurationView } from '../model-settings-types';
import type { NotificationInput } from '../notification-center-store';
import type { useSettingsDisplayPreferences } from '../settings-display-preferences';
import { ToolIcon } from '../tool-icon';
import { Items } from '../ui/Items';
import { Empty } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ModelItem } from './ModelItem';
import type { ModelActions } from './useModelActions';

/** With this many models or fewer there is nothing to search. */
const FEW = 5;

type Preferences = ReturnType<typeof useSettingsDisplayPreferences>;

/** The models of one provider, through one of its connections. */
export function ModelList({
  actions,
  display,
  endpoint,
  headingRef,
  provider,
  settings,
  writeUnavailableReason,
  onAdd,
  onBrowse,
  onConfigure,
  onDisplay: saveDisplay,
  onEdit,
  onNotify,
}: {
  actions: ModelActions;
  display: Preferences[0];
  endpoint: ProviderConfigurationView['endpoints'][number] | undefined;
  /** Takes the keyboard after the model it was on is deleted. */
  headingRef: RefObject<HTMLHeadingElement | null>;
  provider: ProviderConfigurationView;
  settings: ModelSettingsProjection;
  writeUnavailableReason: string | undefined;
  onAdd: () => void;
  onBrowse: () => void;
  onConfigure: () => void;
  onDisplay: Preferences[1];
  onEdit: (profileId: string) => void;
  onNotify: (notification: NotificationInput) => void;
}) {
  const [words, setWords] = useState('');
  const models = (endpoint?.model_order ?? []).flatMap((id) => {
    const profile = settings.registry.models[id];
    return profile === undefined ? [] : [profile];
  });
  // Each provider keeps its own choice; its connections share it.
  const onlyReady = display.configuredOnlyProviders.includes(provider.id);
  const query = words.trim().toLowerCase();
  const filtering = onlyReady || query !== '';
  const shown = models
    .filter((model) => (!onlyReady || isProfileReady(model)) && profileMatches(model, query))
    .sort((a, b) => modelNameOrder.compare(a.display_name, b.display_name));
  const title = `${provider.name} 的模型`;
  const credential = settings.active_credentials.find(
    (item) => item.endpoint_id === endpoint?.id && item.slot_name === 'api-key',
  );
  return (
    <section aria-label={title} className="model-list">
      <header className="group-name">
        <h3 ref={headingRef} tabIndex={-1}>
          {title}
        </h3>
        <b>{filtering ? `${shown.length}/${models.length}` : models.length}</b>
        <div className="tile-actions">
          {provider.endpoints.length > 1 ? (
            <select
              aria-label="连接"
              className="small-field"
              value={endpoint?.id ?? ''}
              onChange={(event) =>
                saveDisplay({
                  modelConnectionByProvider: {
                    ...display.modelConnectionByProvider,
                    [provider.id]: event.target.value,
                  },
                })
              }
            >
              {provider.endpoints.map((each) => (
                <option key={each.id} value={each.id}>
                  {each.display_name}
                </option>
              ))}
            </select>
          ) : null}
          {models.length > FEW || query ? (
            <input
              aria-label="搜索模型"
              className="line-field list-search"
              placeholder="搜索"
              type="search"
              value={words}
              onChange={(event) => setWords(event.target.value)}
            />
          ) : null}
          {onlyReady || models.some((model) => !isProfileReady(model)) ? (
            <button
              aria-pressed={onlyReady}
              className="chip"
              type="button"
              onClick={() => {
                const others = display.configuredOnlyProviders.filter((id) => id !== provider.id);
                saveDisplay({
                  configuredOnlyProviders: onlyReady ? others : [...others, provider.id],
                });
              }}
            >
              只看已配置
            </button>
          ) : null}
          {endpoint === undefined ? null : (
            <>
              {provider.catalogProviderId === undefined ? null : (
                <Stone label="浏览模型列表" onClick={onBrowse}>
                  <AppIcon name="book" />
                </Stone>
              )}
              <Stone
                disabled={writeUnavailableReason !== undefined}
                label="手工添加模型"
                tip={writeUnavailableReason}
                onClick={onAdd}
              >
                <AppIcon name="plus" />
              </Stone>
            </>
          )}
          <Stone label={`配置 ${provider.name}`} tip="编辑提供商" onClick={onConfigure}>
            <ToolIcon name="pencil" />
          </Stone>
        </div>
      </header>
      {endpoint !== undefined && shown.length ? (
        <Items label={title}>
          {shown.map((model) => (
            <ModelItem
              key={model.id}
              actions={actions}
              credentialState={credential?.state}
              endpoint={endpoint}
              isDefault={settings.default_model_profile_id === model.id}
              model={model}
              writeUnavailableReason={writeUnavailableReason}
              onEdit={() => onEdit(model.id)}
              onNotify={onNotify}
            />
          ))}
        </Items>
      ) : (
        <Empty>
          {models.length ? '没有符合的模型' : endpoint ? '还没有模型' : '先给它添加一个连接'}
        </Empty>
      )}
    </section>
  );
}
