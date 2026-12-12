import type { PointerEvent } from 'react';

// Measure just the hovered controls. Enlarging their hit area would break text
// selection, drag gestures and clicks inside the page.
function track(event: PointerEvent<HTMLElement>) {
  const host = event.currentTarget;
  if (event.pointerType === 'touch') return;
  const last = host.lastElementChild;
  const actions = last?.classList.contains('icon-button')
    ? last
    : host.querySelector('.message-demo-actions');
  if (!actions) return;
  const { left, right, top, bottom } = actions.getBoundingClientRect();
  host.toggleAttribute(
    'data-actions-near',
    event.clientX >= left - 28 &&
      event.clientX <= right + 28 &&
      event.clientY >= top - 20 &&
      event.clientY <= bottom + 20,
  );
}

function clear(event: PointerEvent<HTMLElement>) {
  event.currentTarget.removeAttribute('data-actions-near');
}

export const cornerActions = {
  onPointerEnter: track,
  onPointerMove: track,
  onPointerLeave: clear,
  onPointerCancel: clear,
};

// Chromium can keep :hover on the toolbar while hit testing inside an
// isolated frame. Only that frame sees its pointer moves. Clear the hint on
// the next move back in the parent, even when no parent pointerleave fired.
let highlightedFrame: HTMLElement | undefined;
function resetFrame() {
  if (!highlightedFrame) return;
  highlightedFrame.removeAttribute('data-actions-near');
  highlightedFrame = undefined;
  window.removeEventListener('pointermove', resetFrame, true);
  document.removeEventListener('pointerleave', resetFrame);
  window.removeEventListener('blur', resetFrame);
}

export function frameProximity(host: HTMLElement, near: boolean) {
  if (near && highlightedFrame === host && host.hasAttribute('data-actions-near')) return;
  resetFrame();
  if (!near) {
    host.removeAttribute('data-actions-near');
    return;
  }
  highlightedFrame = host;
  host.setAttribute('data-actions-near', 'frame');
  window.addEventListener('pointermove', resetFrame, { capture: true, passive: true });
  document.addEventListener('pointerleave', resetFrame);
  window.addEventListener('blur', resetFrame);
}

export function forgetFrame(host: HTMLElement) {
  if (highlightedFrame === host) resetFrame();
}
