import type { GraphTag, WorkspaceId } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { Segmented } from '../ui/Segmented';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { Stone } from '../ui/Stone';
import { DEFAULT_FILTERS, activeFilters, type Filters } from './filters';

interface Props {
  readonly id: string;
  readonly view: WorkspaceId | undefined;
  readonly filters: Filters;
  readonly onFilters: (filters: Filters) => void;
  readonly tags: readonly GraphTag[];
  /** The chosen automatic tag, when Core said it no longer exists. */
  readonly expiredTag: string | undefined;
  readonly categories: readonly string[];
}

const DAY_MS = 86_400_000;

export function CanvasFilters({ id, view, filters, onFilters, ...props }: Props) {
  const set = (patch: Partial<Filters>) => onFilters({ ...filters, ...patch });
  return (
    <div className="memory-filters" id={id} role="group" aria-label="筛选">
      <SwitchRow
        name="历史"
        hint="已取代和已归档的记忆"
        checked={filters.history}
        onChange={(history) => set({ history })}
      >
        {activeFilters(filters, view) ? (
          <Stone label="清除筛选" onClick={() => onFilters(DEFAULT_FILTERS)}>
            <AppIcon name="eraser" />
          </Stone>
        ) : null}
      </SwitchRow>
      <SwitchRow
        name="项目事件"
        checked={filters.projectEvents}
        onChange={(projectEvents) => set({ projectEvents })}
      />
      <ValueRow name="标签">
        <select
          aria-label="标签"
          className="small-field"
          value={filters.tag?.id ?? ''}
          onChange={(e) =>
            set({ tag: props.tags.find((tag) => tag.id === e.target.value) ?? null })
          }
        >
          <option value="">全部</option>
          {props.tags.map((tag) => (
            <option key={tag.id} value={tag.id}>
              {`${tag.label}${
                tag.id === props.expiredTag
                  ? '（自动，已过期）'
                  : tag.source === 'automatic'
                    ? '（自动）'
                    : ''
              }`}
            </option>
          ))}
        </select>
      </ValueRow>
      <ValueRow name="类别">
        <select
          aria-label="类别"
          className="small-field"
          value={filters.category ?? ''}
          onChange={(e) => set({ category: e.target.value || null })}
        >
          <option value="">全部</option>
          {props.categories.map((category) => (
            <option key={category} value={category}>
              {category}
            </option>
          ))}
        </select>
      </ValueRow>
      <ValueRow name="修改时间">
        <Segmented
          label="修改时间"
          options={[
            ['0', '不限'],
            ['7', '7 天'],
            ['30', '30 天'],
            ['90', '90 天'],
          ]}
          value={String(filters.since?.days ?? 0)}
          onChange={(value) => {
            const days = Number(value);
            set({
              since: days ? { days, at: new Date(Date.now() - days * DAY_MS).toISOString() } : null,
            });
          }}
        />
      </ValueRow>
      <ValueRow name="线" hint="写明：手动连的与笔记里的">
        <Segmented
          label="线"
          options={[
            ['all', '全部'],
            ['automatic', '算出'],
            ['explicit', '写明'],
          ]}
          value={filters.lines}
          onChange={(lines) => set({ lines })}
        />
      </ValueRow>
      {!view ? (
        <ValueRow name="范围">
          <Segmented
            label="范围"
            options={[
              ['all', '全部'],
              ['global', '全局'],
              ['project', '项目'],
            ]}
            value={filters.scope}
            onChange={(scope) => set({ scope })}
          />
        </ValueRow>
      ) : null}
    </div>
  );
}
