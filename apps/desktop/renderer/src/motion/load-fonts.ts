/** The typefaces the pages are set in: weight, size in CSS pixels, and the face's variable. */
const SET_IN: readonly (readonly [weight: number, sizes: readonly number[], face: string])[] = [
  [400, [11, 11.5, 12, 12.5, 13, 14, 14.5, 15], '--font-ui'],
  [500, [12, 12.5, 13], '--font-ui'],
  [600, [12, 12.5, 13, 14, 15], '--font-ui'],
  [400, [11, 12, 12.5, 13, 14.5], '--font-mono'],
];

/**
 * Decodes the interface's fonts one at a time while the window is idle, so that the first page
 * that needs one does not wait for it. The serif face only sets long text and loads with it.
 */
export function loadFontsWhenIdle(): void {
  if (typeof requestIdleCallback !== 'function' || !document.fonts) return;
  const waiting = [...document.fonts].filter(
    (face) => face.status === 'unloaded' && !face.family.includes('Serif'),
  );
  const next = () => {
    const face = waiting.pop();
    if (!face) return keepFontsReady();
    void face
      .load()
      .catch(() => undefined)
      .then(() => requestIdleCallback(next));
  };
  requestIdleCallback(next);
}

/**
 * Chromium sets up a variable font for every weight and size that is on screen, and drops it again
 * once nothing uses it. Chinese text takes up to 13 ms for each, so a page with sizes of its own
 * held the window up whenever it came back. One unseen character in each keeps them.
 */
function keepFontsReady(): void {
  const kept = document.createElement('div');
  kept.ariaHidden = 'true';
  kept.dataset.keptFonts = '';
  kept.style.cssText =
    'position:fixed;width:0;height:0;overflow:hidden;visibility:hidden;contain:strict';
  document.body.append(kept);
  const waiting = SET_IN.flatMap(([weight, sizes, face]) =>
    sizes.map((size) => `${weight} ${size}px var(${face})`),
  );
  const next = () => {
    const font = waiting.shift();
    if (!font) return;
    const sample = document.createElement('span');
    sample.style.font = font;
    sample.textContent = '的 a';
    kept.append(sample);
    // Setting it up is this moment's work, not the next frame's.
    void sample.offsetWidth;
    requestIdleCallback(next);
  };
  requestIdleCallback(next);
}
