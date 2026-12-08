import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { NO_RELEASES, type AppReleases } from '../../../shared/app-releases';
import type { AppUpdateState } from '../../../shared/app-updates';
import { AppIcon } from '../app-icons';
import { MarkdownBody } from '../markdown-body';
import { day } from '../ui/dates';
import { Tile } from '../ui/SettingsPage';
import { SkeletonRows } from '../ui/SkeletonRows';
import { Stone } from '../ui/Stone';
import './release-notes.css';

/**
 * What the released versions brought, as their releases say: this one's first, the others a click
 * away. Read again when a check finds another version.
 */
export function ReleaseNotes({ state }: { state: AppUpdateState | undefined }) {
  const [read, setRead] = useState<AppReleases>();
  const [chosen, setChosen] = useState<string>();
  const [reading, setReading] = useState(false);
  const latest = state?.latest?.version;
  const load = useCallback(
    (refresh: boolean) => window.aura.v1.appReleases(refresh).catch(() => NO_RELEASES),
    [],
  );
  useEffect(() => {
    let live = true;
    void load(false).then((next) => {
      if (live) setRead(next);
    });
    return () => {
      live = false;
    };
  }, [latest, load]);
  const refresh = async () => {
    setReading(true);
    setRead(await load(true));
    setReading(false);
  };

  const releases = read?.releases ?? [];
  const shown =
    releases.find(({ version }) => version === chosen) ??
    releases.find(({ version }) => version === state?.current) ??
    releases[0];
  // Opened on an older version, the list starts where that version can be seen.
  const list = useRef<HTMLUListElement>(null);
  const first = read === undefined ? undefined : state?.current;
  useLayoutEffect(() => {
    const row = list.current?.querySelector<HTMLElement>('[aria-pressed="true"]');
    if (first && row && list.current)
      list.current.scrollTop = row.offsetTop - list.current.offsetTop - row.offsetHeight * 2;
  }, [first]);
  return (
    <Tile
      name="版本介绍"
      className="release-notes"
      actions={
        <Stone
          busy={reading}
          label="重新读取版本介绍"
          tip="重新读取"
          onClick={() => void refresh()}
        >
          <AppIcon name="refresh" />
        </Stone>
      }
    >
      {read === undefined ? (
        <SkeletonRows label="正在读取版本介绍" rows={4} />
      ) : shown === undefined ? (
        <p className="release-none" role="status">
          {read.failed ? '没有读到版本介绍，请检查网络后重新读取' : '还没有版本介绍'}
        </p>
      ) : (
        <div className="release-body">
          <ul aria-label="版本" ref={list}>
            {releases.map(({ version, published_at }) => (
              <li key={version}>
                <button
                  aria-pressed={version === shown.version}
                  className="release-version"
                  onClick={() => setChosen(version)}
                  type="button"
                >
                  <b>{version}</b>
                  {version === state?.current ? <span className="tag">当前</span> : null}
                  {version === latest ? <span className="tag">新版本</span> : null}
                  {published_at ? <time dateTime={published_at}>{day(published_at)}</time> : null}
                </button>
              </li>
            ))}
          </ul>
          <article aria-label={`Aura ${shown.version}`} key={shown.version}>
            <MarkdownBody text={shown.notes} />
          </article>
        </div>
      )}
    </Tile>
  );
}
