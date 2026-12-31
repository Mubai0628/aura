import { createContext } from 'react';

export const COLLAPSED_PREVIEW_THRESHOLD = 8000;
export const COLLAPSED_PREVIEW_TARGET = 5500;
const GUARANTEED_COLLAPSIBLE_BYTES = 16_000;

/** Text longer than the preview threshold always overflows two viewport heights and collapses. */
export function isGuaranteedCollapsibleText(text: string): boolean {
  return text.length > COLLAPSED_PREVIEW_THRESHOLD;
}

/** Byte-size check for messages whose full text has not yet paged into the renderer. */
export function isGuaranteedCollapsibleBytes(totalBytes: number): boolean {
  return totalBytes > GUARANTEED_COLLAPSIBLE_BYTES;
}

/**
 * Cuts a collapsed user message near a paragraph or line boundary so Markdown parsing stays fast
 * during send flight and initial render without splitting lines mid-token.
 */
export function sliceCollapsedMarkdownPrefix(text: string): string {
  if (text.length <= COLLAPSED_PREVIEW_THRESHOLD) return text;
  let bestParagraph = -1;
  let searchFrom = 3000;
  while (searchFrom < COLLAPSED_PREVIEW_THRESHOLD) {
    const idx = text.indexOf('\n\n', searchFrom);
    if (idx === -1 || idx >= COLLAPSED_PREVIEW_THRESHOLD) break;
    if (
      bestParagraph === -1 ||
      Math.abs(idx - COLLAPSED_PREVIEW_TARGET) < Math.abs(bestParagraph - COLLAPSED_PREVIEW_TARGET)
    ) {
      bestParagraph = idx;
    }
    searchFrom = idx + 2;
  }
  if (bestParagraph !== -1) return text.slice(0, bestParagraph);
  const nextLine = text.indexOf('\n', COLLAPSED_PREVIEW_TARGET);
  if (nextLine !== -1 && nextLine < COLLAPSED_PREVIEW_THRESHOLD) {
    return text.slice(0, nextLine);
  }
  const prevLine = text.lastIndexOf('\n', COLLAPSED_PREVIEW_TARGET);
  return text.slice(0, prevLine > 2500 ? prevLine : COLLAPSED_PREVIEW_TARGET);
}

/** Tells `MessageText` when its enclosing user bubble is clipped to the collapsed preview. */
export const UserCollapsedRenderContext = createContext(false);
