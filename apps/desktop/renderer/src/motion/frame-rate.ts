/** Kept in the window too: the startup screen draws before Core can be asked. */
const KEY = 'aura.ui.v1.frame-rate';
const CAPPED_GAP_MS = 1000 / 30 - 2;

function stored(): boolean {
  try {
    return window.localStorage.getItem(KEY) !== 'capped';
  } catch {
    return true;
  }
}

let high = stored();

/** 设置 → 通用 → 高帧模式. */
export function setHighFrameRate(value: boolean): void {
  if (value === high) return;
  high = value;
  try {
    if (value) window.localStorage.removeItem(KEY);
    else window.localStorage.setItem(KEY, 'capped');
  } catch {
    // The choice still holds for this window.
  }
}

/**
 * Whether a picture drawn at `last` is due again at `now`: at every refresh of the screen, or 30
 * times a second at most while 高帧模式 is off.
 */
export const frameDue = (now: number, last: number): boolean =>
  high || last === 0 || now - last >= CAPPED_GAP_MS;
