import type { UnseenNoticeKind, UnseenSessionNotice } from '../../shared/notifications.js';

export interface AttentionBadgeDeps {
  /**
   * Shows the taskbar overlay badge for these conversations, or clears it when empty; the window's
   * sidebar marks the same conversations with their notice kinds.
   */
  apply(unseen: readonly string[], entries: readonly UnseenSessionNotice[]): void;
  inFront(sessionId: string): boolean;
}

/**
 * Tracks conversations with a notification the user has not looked at yet, along with each
 * conversation's latest notice kind, until the conversation is shown in front or cleared.
 */
export class AttentionBadge {
  readonly #unseen = new Map<string, UnseenNoticeKind>();
  readonly #deps: AttentionBadgeDeps;

  constructor(deps: AttentionBadgeDeps) {
    this.#deps = deps;
  }

  get count(): number {
    return this.#unseen.size;
  }

  /** The conversations with a notification not looked at, oldest first. */
  get unseen(): string[] {
    return [...this.#unseen.keys()];
  }

  /** The conversations and their notice kinds, oldest first. */
  get entries(): UnseenSessionNotice[] {
    return [...this.#unseen.entries()].map(([sessionId, kind]) => ({ sessionId, kind }));
  }

  add(sessionId: string, kind: UnseenNoticeKind = 'completed'): void {
    if (this.#unseen.get(sessionId) === kind) return;
    this.#unseen.set(sessionId, kind);
    this.#deps.apply(this.unseen, this.entries);
  }

  /** Forgets entries matching `predicate`. */
  clearMatching(predicate: (sessionId: string, kind: UnseenNoticeKind) => boolean): void {
    let changed = false;
    for (const [sessionId, kind] of [...this.#unseen.entries()]) {
      if (predicate(sessionId, kind)) {
        this.#unseen.delete(sessionId);
        changed = true;
      }
    }
    if (changed) this.#deps.apply(this.unseen, this.entries);
  }

  /** Forgets the conversations in front now. */
  look(): void {
    let changed = false;
    for (const sessionId of [...this.#unseen.keys()])
      if (this.#deps.inFront(sessionId)) {
        this.#unseen.delete(sessionId);
        changed = true;
      }
    if (changed) this.#deps.apply(this.unseen, this.entries);
  }
}

export type BadgeTone = 'warning' | 'danger' | 'completed';

/** High-resolution square size so Windows scales the overlay crisply on high-DPI taskbars. */
export const BADGE_SIZE = 32;
/** Alias kept for callers importing the legacy constant name. */
export const RED_DOT_SIZE = BADGE_SIZE;

const BADGE_COLORS: Record<
  BadgeTone,
  { core: readonly [number, number, number]; top: readonly [number, number, number] }
> = {
  // Amber for waiting on user input/approval.
  warning: { core: [0x24, 0x7c, 0xc6], top: [0x4c, 0xa8, 0xe8] },
  // Muted crimson for failures or paused turns.
  danger: { core: [0x44, 0x42, 0xb8], top: [0x68, 0x66, 0xd4] },
  // Slate-teal for completed unseen results and app updates.
  completed: { core: [0x9c, 0x78, 0x35], top: [0xbe, 0x9b, 0x56] },
};

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

/**
 * Draws an anti-aliased BGRA overlay disc with a subtle drop shadow, crisp white rim, and
 * soft top-left gradient fill so the taskbar badge never looks jagged.
 */
export function badgePixels(tone: BadgeTone): Buffer {
  const pixels = Buffer.alloc(BADGE_SIZE * BADGE_SIZE * 4);
  const center = (BADGE_SIZE - 1) / 2;
  const outerRadius = 12.2;
  const innerRadius = 9.0;
  const palette = BADGE_COLORS[tone];
  for (let y = 0; y < BADGE_SIZE; y += 1) {
    for (let x = 0; x < BADGE_SIZE; x += 1) {
      const distance = Math.hypot(x - center, y - center);
      const shadowDistance = Math.hypot(x - center, y - (center + 1.1));
      const shadowAlpha =
        (1 - smoothstep(outerRadius - 0.5, outerRadius + 2.2, shadowDistance)) * 0.24;
      const rimCoverage = 1 - smoothstep(outerRadius - 0.75, outerRadius + 0.75, distance);
      const innerCoverage = 1 - smoothstep(innerRadius - 0.75, innerRadius + 0.75, distance);

      // Subtle vertical highlight across the colored disc (BGR order).
      const gloss = Math.max(0, Math.min(1, 1 - (y - (center - innerRadius)) / (innerRadius * 2)));
      const fillB = palette.core[0] + (palette.top[0] - palette.core[0]) * gloss;
      const fillG = palette.core[1] + (palette.top[1] - palette.core[1]) * gloss;
      const fillR = palette.core[2] + (palette.top[2] - palette.core[2]) * gloss;

      // Blend white rim over shadow, then inner color over rim.
      const rimB = 0xff;
      const rimG = 0xff;
      const rimR = 0xff;

      let outA = shadowAlpha;
      let outB = 0x18 * shadowAlpha;
      let outG = 0x18 * shadowAlpha;
      let outR = 0x18 * shadowAlpha;

      outB = rimB * rimCoverage + outB * (1 - rimCoverage);
      outG = rimG * rimCoverage + outG * (1 - rimCoverage);
      outR = rimR * rimCoverage + outR * (1 - rimCoverage);
      outA = rimCoverage + outA * (1 - rimCoverage);

      outB = fillB * innerCoverage + outB * (1 - innerCoverage);
      outG = fillG * innerCoverage + outG * (1 - innerCoverage);
      outR = fillR * innerCoverage + outR * (1 - innerCoverage);
      outA = innerCoverage + outA * (1 - innerCoverage);

      if (outA <= 0.002) continue;
      const at = (y * BADGE_SIZE + x) * 4;
      // Straight (non-premultiplied) BGRA expected by nativeImage.createFromBitmap.
      pixels[at] = Math.round(Math.max(0, Math.min(255, outB / outA)));
      pixels[at + 1] = Math.round(Math.max(0, Math.min(255, outG / outA)));
      pixels[at + 2] = Math.round(Math.max(0, Math.min(255, outR / outA)));
      pixels[at + 3] = Math.round(Math.max(0, Math.min(255, outA * 255)));
    }
  }
  return pixels;
}

/** Anti-aliased danger badge pixels, kept under the legacy export name. */
export function redDotPixels(): Buffer {
  return badgePixels('danger');
}
