import type { ReactNode } from 'react';
import type { IconName } from '../app-icons';
import { Empty, PageAlert } from './SettingsPage';
import { SkeletonRows } from './SkeletonRows';

/** A page's list, or what stands in its place until it has been read. */
export function ListArea({
  coreReady,
  icon,
  noun,
  error,
  read,
  empty,
  onRetry,
  children,
}: {
  coreReady: boolean;
  /** The page's picture, for its empty list. */
  icon?: IconName | undefined;
  /** What is listed: Hook、插件. */
  noun: string;
  error: string | undefined;
  read: boolean;
  empty: boolean;
  onRetry: () => void;
  children: ReactNode;
}) {
  if (!coreReady)
    return (
      <p className="page-note" role="status">
        Aura Core 还没有就绪，现在读不到{noun}。
      </p>
    );
  if (error)
    return (
      <PageAlert>
        {error}
        <button className="button is-small" type="button" onClick={onRetry}>
          重试
        </button>
      </PageAlert>
    );
  if (!read) return <SkeletonRows label={`正在读取${noun}`} />;
  return empty ? <Empty icon={icon}>还没有{noun}</Empty> : children;
}
