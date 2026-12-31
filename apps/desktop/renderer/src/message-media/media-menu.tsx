import { AppIcon } from '../app-icons';
import { fileMenuEntries, type FileActionScope } from '../files/file-menu';
import { PixelIcon } from '../pixel-icons/PixelIcon';
import { art } from '../pixel-icons/pixel-art';
import { ToolIcon } from '../tool-icon';
import type { MenuEntry } from '../ui/useContextMenu';
import type { usePreviewExpansion } from './usePreviewExpansion';

const volume = art(
  3,
  `
.......#....#
......##.....#
.....#.#..#...#
.####..#...#..#
.#.....#...#..#
.#.....#...#..#
.####..#...#..#
.....#.#..#...#
......##.....#
.......#....#
`,
);
const mute = art(
  3,
  `
.......#
......##
.....#.#..#...#
.####..#...#.#
.#.....#....#
.#.....#....#
.####..#...#.#
.....#.#..#...#
......##
.......#
`,
);

export function mediaMenu(
  scope: FileActionScope,
  path: string,
  host: HTMLElement,
  preview: Pick<ReturnType<typeof usePreviewExpansion>, 'label' | 'toggle' | 'expanded'>,
): MenuEntry[] {
  const actions: MenuEntry[] = [];
  const player = host.querySelector<HTMLMediaElement>('audio, video');
  if (player) {
    const paused = player.paused;
    const muted = player.muted;
    actions.push(
      {
        label: paused ? '播放' : '暂停',
        icon: <ToolIcon name={paused ? 'play' : 'pause'} size={14} />,
        run: () => {
          if (paused)
            void player.play().catch(() => scope.notify('播放失败，请检查媒体文件后重试。'));
          else player.pause();
        },
      },
      {
        label: muted ? '取消静音' : '静音',
        icon: <PixelIcon art={muted ? volume : mute} size={14} />,
        run: () => {
          player.muted = !muted;
        },
      },
    );
  }
  if (host.querySelector('video,img'))
    actions.push({
      label: preview.label,
      icon: <AppIcon name={preview.expanded ? 'shrink' : 'expand'} size={14} />,
      run: preview.toggle,
    });
  if (actions.length) actions.push('separator');
  return [...actions, ...fileMenuEntries(scope, path, 'conversation')];
}
