import { still } from '../motion/still';

/** An answered card goes before the conversation moves on without it. */
export async function leaveDock(card: HTMLElement | null) {
  if (card && !still())
    await card
      .animate([{ opacity: 1 }, { opacity: 0, transform: 'translateY(14px)' }], {
        duration: 200,
        easing: 'ease-in',
        fill: 'forwards',
      })
      .finished.catch(() => undefined);
}
