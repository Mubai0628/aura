// What each released version of Aura brought: its notes as published with it.

export const APP_RELEASES_CHANNEL = 'aura:v1:app-releases';

export interface AppReleaseNotes {
  version: string;
  published_at: string | null;
  /** Markdown, as written for the release. */
  notes: string;
}

export interface AppReleases {
  /** Newest first. */
  releases: AppReleaseNotes[];
  /** The list could not be read from the network; what was kept before is here. */
  failed: boolean;
}

export const NO_RELEASES: AppReleases = { releases: [], failed: true };

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

export function isAppReleaseNotes(value: unknown): value is AppReleaseNotes {
  return (
    isRecord(value) &&
    typeof value.version === 'string' &&
    (value.published_at === null || typeof value.published_at === 'string') &&
    typeof value.notes === 'string'
  );
}

/** What Main sent, or no releases when it does not have the expected shape. */
export function readAppReleases(value: unknown): AppReleases {
  return isRecord(value) &&
    typeof value.failed === 'boolean' &&
    Array.isArray(value.releases) &&
    value.releases.every(isAppReleaseNotes)
    ? { releases: value.releases, failed: value.failed }
    : NO_RELEASES;
}
