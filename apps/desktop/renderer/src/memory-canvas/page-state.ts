import { useEffect, useState, type Dispatch, type SetStateAction } from 'react';
import type { WorkspaceId } from '@aura/contracts/generated';
import { DEFAULT_FILTERS, type Filters } from './filters';

export type CanvasProject = { id: WorkspaceId; title: string };
export type DrawerPage = 'general' | 'vectors' | 'hidden' | 'forgotten' | 'keys';
export type ToolPanel = 'filters' | 'legend';

/** Where a canvas was looking. */
export interface Looking {
  /** The world point in the middle of the window. */
  readonly middle: { readonly x: number; readonly y: number; readonly zoom: number };
  /** What the view was fitted to; left out once the user has moved it. */
  readonly fitted?: string | undefined;
  /** The chosen memory the view has already been moved for. */
  readonly chosen?: string | undefined;
}

/**
 * What the memory page shows. Leaving the page, or Aura, and coming back changes none of it.
 * What lasts a moment is not here: messages, menus, dialogs, a link being drawn.
 */
interface PageState {
  project: CanvasProject | undefined;
  layout: 'canvas' | 'list';
  filters: Filters;
  search: string;
  selected: string | undefined;
  selectedLink: string | undefined;
  panel: ToolPanel | undefined;
  drawer: boolean;
  drawerPage: DrawerPage;
  /** By view: a project's id, or `global`. */
  looking: Record<string, Looking>;
  list: Record<string, { readonly limit: number; readonly top: number }>;
}

const KEY = 'aura.ui.v1.memory-page';
const WRITE_MS = 250;
const DAY_MS = 86_400_000;

const initial = (): PageState => ({
  project: undefined,
  layout: 'canvas',
  filters: DEFAULT_FILTERS,
  search: '',
  selected: undefined,
  selectedLink: undefined,
  panel: undefined,
  drawer: false,
  drawerPage: 'general',
  looking: {},
  list: {},
});

let state: PageState | undefined;
let writing: ReturnType<typeof setTimeout> | undefined;

function read(): PageState {
  try {
    const stored = JSON.parse(window.localStorage.getItem(KEY) ?? '{}') as Partial<PageState>;
    const filters = { ...DEFAULT_FILTERS, ...stored.filters };
    // “The last 7 days” are counted from now, not from when they were chosen.
    const since = filters.since && {
      days: filters.since.days,
      at: new Date(Date.now() - filters.since.days * DAY_MS).toISOString(),
    };
    return { ...initial(), ...stored, filters: { ...filters, since } };
  } catch {
    return initial();
  }
}

export const pageState = (): Readonly<PageState> => (state ??= read());

export function keepPageState(change: Partial<PageState>): void {
  state = { ...pageState(), ...change };
  clearTimeout(writing);
  writing = setTimeout(() => {
    try {
      window.localStorage.setItem(KEY, JSON.stringify(state));
    } catch {
      // What cannot be stored is kept until Aura closes.
    }
  }, WRITE_MS);
}

/** `useState` for a part of the page that stays as it is when the page is left. */
export function usePageState<K extends keyof PageState>(
  key: K,
): [PageState[K], Dispatch<SetStateAction<PageState[K]>>] {
  const [value, setValue] = useState<PageState[K]>(() => pageState()[key]);
  useEffect(() => {
    if (pageState()[key] !== value) keepPageState({ [key]: value });
  }, [key, value]);
  return [value, setValue];
}

/** Starts over; `stored` keeps what was written, as closing Aura does. */
export function resetPageStateForTests(stored?: 'stored'): void {
  clearTimeout(writing);
  state = undefined;
  if (!stored && typeof window !== 'undefined') window.localStorage?.removeItem(KEY);
}
