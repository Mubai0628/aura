import { useState } from 'react';
import { AppIcon } from '../app-icons';
import type { ProviderCatalogItem, ProviderConfigurationView } from '../model-settings-types';
import { ProviderIcon } from '../ProviderIcon';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

/** How many of the catalog's providers show at first: whole rows in six, four, three or two columns. */
const FIRST_SHOWN = 24;

/** The providers added to Aura, one of them chosen, and a card to add one of the user's own. */
export function OwnProviders({
  providers,
  selectedId,
  addUnavailable,
  onAdd,
  onSelect,
}: {
  providers: readonly ProviderConfigurationView[];
  selectedId: string | undefined;
  /** Why none can be added now. */
  addUnavailable: string | undefined;
  onAdd: () => void;
  onSelect: (provider: ProviderConfigurationView) => void;
}) {
  return (
    <section aria-label="提供商" className="providers">
      {providers.map((provider) => (
        <button
          key={provider.id}
          aria-label={provider.name}
          aria-pressed={provider.id === selectedId}
          className="provider"
          type="button"
          onClick={() => onSelect(provider)}
        >
          <Mark provider={provider} />
          <span>{provider.name}</span>
          <b>{provider.models.length}</b>
        </button>
      ))}
      <button
        className="provider"
        disabled={addUnavailable !== undefined}
        title={addUnavailable}
        type="button"
        onClick={onAdd}
      >
        <i aria-hidden="true">
          <AppIcon name="plus" size={14} />
        </i>
        <span>添加提供商</span>
      </button>
    </section>
  );
}

/** The catalog's providers that are not added yet; pressing one opens it. */
export function ProviderDirectory({
  providers,
  unavailable,
  onOpen,
}: {
  providers: readonly ProviderCatalogItem[];
  /** Why the catalog has no copy to show; none when it has one. */
  unavailable: string | undefined;
  onOpen: (provider: ProviderCatalogItem) => void;
}) {
  const [all, setAll] = useState(false);
  const [words, setWords] = useState('');
  const query = words.trim().toLowerCase();
  const found = query
    ? providers.filter((provider) => provider.name.toLowerCase().includes(query))
    : providers;
  const shown = all || query ? found : found.slice(0, FIRST_SHOWN);
  return (
    <section aria-label="目录">
      <GroupName name="目录" count={query ? `${found.length}/${providers.length}` : found.length}>
        {providers.length > FIRST_SHOWN ? (
          <>
            <input
              aria-label="搜索提供商"
              className="line-field list-search"
              placeholder="搜索"
              type="search"
              value={words}
              onChange={(event) => setWords(event.target.value)}
            />
            <Stone
              aria-expanded={all}
              disabled={query !== ''}
              label={all ? '收起目录' : '展开目录'}
              tip={all ? '收起' : '全部'}
              onClick={() => setAll(!all)}
            >
              <AppIcon name={all ? 'shrink' : 'expand'} />
            </Stone>
          </>
        ) : null}
      </GroupName>
      {shown.length ? (
        <div className="providers">
          {shown.map((provider) => (
            <button
              key={provider.id}
              aria-label={`配置 ${provider.name}`}
              className="provider"
              data-only={
                provider.configurationClass === 'catalog_information_only' ? '' : undefined
              }
              title={
                provider.configurationClass === 'catalog_information_only'
                  ? '仅目录信息'
                  : undefined
              }
              type="button"
              onClick={() => onOpen(provider)}
            >
              <Mark provider={provider} />
              <span>{provider.name}</span>
              <b>{provider.catalogModelCount}</b>
            </button>
          ))}
        </div>
      ) : (
        <p className="page-note" role="status">
          {query ? '没有符合的提供商' : (unavailable ?? '目录里没有别的提供商')}
        </p>
      )}
    </section>
  );
}

const Mark = ({ provider }: { provider: ProviderCatalogItem }) => (
  <i aria-hidden="true">
    <ProviderIcon fallbackInitial={provider.initials.slice(0, 1)} iconUrl={provider.iconUrl} />
  </i>
);
