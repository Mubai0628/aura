import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import {
  isAppReleaseNotes,
  type AppReleaseNotes,
  type AppReleases,
} from '../../shared/app-releases.js';
import { compareVersions, releaseVersion } from './feed.js';

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/** What a GitHub releases listing says about each published version, newest first. */
function notesOf(listing: unknown): AppReleaseNotes[] {
  if (!Array.isArray(listing)) return [];
  return listing
    .flatMap((value: unknown): AppReleaseNotes[] => {
      if (!isRecord(value) || value.draft === true || value.prerelease === true) return [];
      const version = releaseVersion(value.tag_name);
      const notes = typeof value.body === 'string' ? value.body.trim().slice(0, 20_000) : '';
      if (!version || !notes) return [];
      const published = typeof value.published_at === 'string' ? value.published_at : null;
      return [{ version, published_at: published, notes }];
    })
    .sort((left, right) => compareVersions(right.version, left.version));
}

/**
 * What each released version brought, for 设置 → 关于与更新. Every check for updates keeps the list
 * it read beside the update settings, so after an update the new version's notes are already here.
 */
export class ReleaseNotes {
  #kept: AppReleaseNotes[] | undefined;
  #fetched = false;

  constructor(
    private readonly options: {
      folder: string;
      current: string;
      /** Reads the releases listing; absent: never over the network. */
      listing?: (() => Promise<unknown>) | undefined;
    },
  ) {}

  /** Keeps what `listing` says; one that says nothing leaves what is kept. */
  async keep(listing: unknown): Promise<void> {
    const notes = notesOf(listing);
    if (notes.length === 0) return;
    this.#kept = notes;
    await mkdir(this.options.folder, { recursive: true });
    await writeFile(this.#file(), `${JSON.stringify(notes)}\n`, 'utf8');
  }

  /**
   * The versions kept. The listing is read first when this version is not among them, once a run,
   * or when `refresh` asks for it.
   */
  async read(refresh: boolean): Promise<AppReleases> {
    this.#kept ??= await this.#stored();
    const known = this.#kept.some(({ version }) => version === this.options.current);
    let failed = false;
    if (this.options.listing && (refresh || (!known && !this.#fetched))) {
      try {
        const listing = await this.options.listing();
        this.#fetched = true;
        // Shown even when it could not be written down.
        await this.keep(listing).catch(() => undefined);
      } catch {
        failed = true;
      }
    }
    return { releases: this.#kept, failed };
  }

  #file(): string {
    return join(this.options.folder, 'releases.json');
  }

  async #stored(): Promise<AppReleaseNotes[]> {
    try {
      const value: unknown = JSON.parse(await readFile(this.#file(), 'utf8'));
      return Array.isArray(value) ? value.filter(isAppReleaseNotes) : [];
    } catch {
      return [];
    }
  }
}
