/**
 * Whether a terminal that is shown takes the keyboard. A terminal opens a moment after it is asked
 * for; one that finishes opening after the user went on pressing keys or clicking somewhere else
 * leaves the keyboard where they are, so what they type does not reach the shell. Presses inside
 * the terminal panel itself do not count.
 */
let presses = 0;
let counting = false;
const opened = new Map<string, { since: number; decided?: { at: number; takes: boolean } }>();

function count(event: Event) {
  const target = event.target;
  if (target instanceof Element && target.closest('.terminal-panel')) return;
  presses += 1;
}

/** Called as a terminal begins opening; the presses so far. */
export function openingBegins(): number {
  if (!counting) {
    counting = true;
    window.addEventListener('keydown', count, true);
    window.addEventListener('pointerdown', count, true);
  }
  return presses;
}

/** The terminal whose opening began at `since` has opened. */
export function openingFinished(terminalId: string, since: number): void {
  opened.set(terminalId, { since });
}

/**
 * Asked each time the terminal is shown. Its first showing after it opened decides, and the same
 * answer holds while nothing else is pressed, as when React runs the same effect again. A later
 * showing, which a press of the user's brought about, takes the keyboard.
 */
export function takesKeyboard(terminalId: string): boolean {
  const entry = opened.get(terminalId);
  if (!entry) return true;
  if (!entry.decided) {
    entry.decided = { at: presses, takes: entry.since === presses };
    return entry.decided.takes;
  }
  if (entry.decided.at === presses) return entry.decided.takes;
  opened.delete(terminalId);
  return true;
}
