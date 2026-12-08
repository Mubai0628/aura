/** Whether nothing should move: the user asked for less motion, or there is no way to tell. */
export const still = () => window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches ?? true;
