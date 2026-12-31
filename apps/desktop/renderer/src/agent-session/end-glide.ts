import { still } from '../motion/still';

/** As long as a card takes to come onto the dock (dock-card.css). */
const GLIDE_MS = 420;
/** The most one frame counts for: the work that brings a card holds frames up, and the way would
    be over before it was seen. */
const FRAME_MS = 17;
const ease = (part: number) => (part < 0.2 ? 5 * part ** 2 : 1 - 1.5625 * (1 - part) ** 3);
/** A line typed into the composer, or a pull at its edge, moves the end less than this. */
const CARD = 24;

/**
 * Keeps a conversation that is followed at its end. When a card takes room on the dock below, or
 * gives it back, the conversation travels there with the card instead of jumping.
 */
export function endGlide() {
  let room: number | undefined;
  /** Where the end was last. */
  let place = 0;
  let glide: { by: number; gone: number } | undefined;
  /** The room the dock took since the last look, when a card did that; negative when it left. */
  const cardCame = (viewport: HTMLElement) => {
    const now = parseFloat(getComputedStyle(viewport).paddingBottom) || 0;
    const taken = now - (room ?? now);
    room = now;
    return Math.abs(taken) < CARD || still() ? 0 : taken;
  };
  const toEnd = (viewport: HTMLElement) => {
    const part = glide ? glide.gone / GLIDE_MS : 1;
    if (!glide || part >= 1) {
      glide = undefined;
      viewport.scrollTop = viewport.scrollHeight;
    } else {
      const end = viewport.scrollHeight - viewport.clientHeight;
      viewport.scrollTop = end - glide.by * (1 - ease(part));
    }
    place = viewport.scrollTop;
  };
  /** Starts the way to an end that a card moved down, from where the conversation is. */
  const startedDown = (viewport: HTMLElement, card: number) => {
    const by = viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop;
    if (card <= 0 || by <= 0) return false;
    glide = { by, gone: 0 };
    return true;
  };
  const run = (viewport: HTMLElement, follows: () => boolean) => {
    let last = performance.now();
    const step = (now: number) => {
      if (!follows()) glide = undefined;
      if (!glide) return;
      // A card that is still filling itself takes more room on the way.
      if (!startedDown(viewport, cardCame(viewport)))
        glide.gone += Math.min(Math.max(now - last, 0), FRAME_MS);
      last = now;
      toEnd(viewport);
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  };
  return {
    /** On its way: where it is says nothing about where the reader wants to be. */
    gliding: () => glide !== undefined,
    /** Where this last put it: what has grown below since then moved nobody. */
    put: (viewport: HTMLElement) => Math.abs(viewport.scrollTop - place) <= 1,
    /** Cancels any pending dock glide without moving scrollTop. */
    cancel: () => {
      glide = undefined;
    },
    /** Snaps immediately to the end and synchronizes cached room/place state. */
    snap: (viewport: HTMLElement) => {
      glide = undefined;
      room = parseFloat(getComputedStyle(viewport).paddingBottom) || 0;
      viewport.scrollTop = viewport.scrollHeight;
      place = viewport.scrollTop;
    },
    /** Another conversation starts at its end. */
    forget: () => {
      room = undefined;
      glide = undefined;
    },
    /** Synchronizes cached dock room without scrolling or triggering layout reads while away. */
    syncRoom: (viewport: HTMLElement) => {
      room = parseFloat(getComputedStyle(viewport).paddingBottom) || 0;
    },
    /** The window or what is in it may have a new size. */
    resized: (viewport: HTMLElement, follows: () => boolean, suppressGlide = false) => {
      if (!follows()) return;
      const card = cardCame(viewport);
      if (suppressGlide) {
        glide = undefined;
        viewport.scrollTop = viewport.scrollHeight;
        place = viewport.scrollTop;
        return;
      }
      const running = glide !== undefined;
      if (startedDown(viewport, card)) {
        if (!running) run(viewport, follows);
        return;
      }
      const by = viewport.scrollHeight - viewport.clientHeight - place;
      toEnd(viewport);
      if (card >= 0 || by >= 0) return;
      // The end is already higher; nothing can be scrolled past it, so the content itself moves.
      for (const child of viewport.children)
        child.animate([{ transform: `translateY(${by}px)` }, { transform: 'translateY(0)' }], {
          composite: 'add',
          duration: GLIDE_MS,
          easing: 'cubic-bezier(0.3, 0.1, 0.2, 1)',
        });
    },
  };
}
