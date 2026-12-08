import type { GraphFacet, GraphFilter1, GraphTag, WorkspaceId } from '@aura/contracts/generated';

export interface Filters {
  readonly history: boolean;
  readonly projectEvents: boolean;
  /** The whole tag, so its name and source stay readable after it leaves the view. */
  readonly tag: GraphTag | null;
  readonly category: string | null;
  /** The cut-off is fixed when chosen, so the open request stays the same between renders. */
  readonly since: { readonly days: number; readonly at: string } | null;
  readonly lines: 'all' | 'automatic' | 'explicit';
  readonly scope: 'all' | 'global' | 'project';
}

export const DEFAULT_FILTERS: Filters = {
  history: false,
  projectEvents: false,
  tag: null,
  category: null,
  since: null,
  lines: 'all',
  scope: 'all',
};

// A changed statement is a recorded action, so it is drawn and filtered with the
// explicit lines; only Aura's computed association counts as automatic.
const AUTOMATIC: readonly GraphFacet[] = ['association'];
const EXPLICIT: readonly GraphFacet[] = [
  'wikilink',
  'changed_statement',
  'related',
  'supersedes',
  'conflicts',
];

/** The server filter for one view. Search stays client-side so context stays on screen. */
export function toFilter(filters: Filters, view: WorkspaceId | undefined): GraphFilter1 {
  const filter: GraphFilter1 = {
    history: filters.history,
    project_events: filters.projectEvents,
    tag_id: filters.tag?.id ?? null,
    category: filters.category,
    updated_since: filters.since?.at ?? null,
    scope: view || filters.scope === 'all' ? null : filters.scope,
  };
  if (filters.lines !== 'all')
    filter.facets = [...(filters.lines === 'automatic' ? AUTOMATIC : EXPLICIT)] as NonNullable<
      GraphFilter1['facets']
    >;
  return filter;
}

export function activeFilters(filters: Filters, view: WorkspaceId | undefined): number {
  return [
    filters.history,
    filters.projectEvents,
    filters.tag !== null,
    filters.category !== null,
    filters.since !== null,
    filters.lines !== 'all',
    !view && filters.scope !== 'all',
  ].filter(Boolean).length;
}
