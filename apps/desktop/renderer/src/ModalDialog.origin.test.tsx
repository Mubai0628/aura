import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import { SmallDialog } from './ui/SmallDialog';

function Launcher() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        打开预览
      </button>
      {open ? (
        <SmallDialog title="预览" onClose={() => setOpen(false)}>
          已载入
        </SmallDialog>
      ) : null}
    </>
  );
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test.each([false, true])(
  'the opening offset locates the trigger, respects reduced motion (%s) and returns focus',
  async (reduced) => {
    vi.stubGlobal(
      'matchMedia',
      vi.fn(() => ({ matches: reduced })),
    );
    const user = userEvent.setup();
    render(<Launcher />);
    const button = screen.getByRole('button', { name: '打开预览' });
    vi.spyOn(button, 'getBoundingClientRect').mockReturnValue(new DOMRect(120, 160, 40, 32));
    await user.click(button);
    const dialog = screen.getByRole('dialog', { name: '预览' });
    const x = dialog.style.getPropertyValue('--dialog-from-x');
    const y = dialog.style.getPropertyValue('--dialog-from-y');
    if (reduced) {
      expect(x + y).toBe('');
    } else {
      expect(parseFloat(x) + window.innerWidth / 2).toBe(140);
      expect(parseFloat(y) + window.innerHeight / 2).toBe(176);
    }
    await user.keyboard('{Escape}');
    expect(document.activeElement).toBe(button);
  },
);
