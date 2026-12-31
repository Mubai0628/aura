export const USER_MESSAGE_COLLAPSE_SCREENS = 2;

export function collapsedUserMessageHeight(viewportHeight: number): number {
  return Math.round(Math.min(Math.max(viewportHeight * 0.42, 220), 420));
}

export function shouldAutoCollapseUserMessage(
  contentHeight: number,
  viewportHeight: number,
): boolean {
  return viewportHeight > 0 && contentHeight > viewportHeight * USER_MESSAGE_COLLAPSE_SCREENS;
}

/**
 * Computes the destination `scrollTop` after collapsing a tall user message so the collapsed
 * bubble stays anchored inside the viewport instead of overshooting upward into earlier turns.
 */
export function computeCollapseTargetScrollTop({
  startScrollTop,
  startScrollHeight,
  clientHeight,
  articleTopInViewport,
  shrinkBy,
  topPadding = 16,
}: {
  startScrollTop: number;
  startScrollHeight: number;
  clientHeight: number;
  articleTopInViewport: number;
  shrinkBy: number;
  topPadding?: number;
}): number {
  const endScrollHeight = Math.max(0, startScrollHeight - Math.max(0, shrinkBy));
  const endMaxScrollTop = Math.max(0, endScrollHeight - Math.max(0, clientHeight));
  if (articleTopInViewport >= topPadding) {
    return Math.min(startScrollTop, endMaxScrollTop);
  }
  const articleOffsetTop = startScrollTop + articleTopInViewport;
  const desiredScrollTop = Math.max(0, articleOffsetTop - topPadding);
  return Math.min(desiredScrollTop, endMaxScrollTop);
}
