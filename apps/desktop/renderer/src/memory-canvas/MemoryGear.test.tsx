import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, expect, test, vi } from 'vitest';
import { APP_ART } from '../pixel-icons/app-art';
import { GEAR_GRID, gearAt } from './gear';
import { MemoryGear } from './MemoryGear';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const total = (covered: Float32Array) => covered.reduce((sum, part) => sum + part, 0);

test('at rest the gear is the settings icon, and a quarter or half turn looks the same', () => {
  const [top, rows] = APP_ART.settings;
  const icon = Array.from({ length: GEAR_GRID * GEAR_GRID }, (_, i) =>
    rows[Math.floor(i / GEAR_GRID) - top]?.[i % GEAR_GRID] === '#' ? 1 : 0,
  );
  for (const turn of [0, Math.PI / 2, Math.PI]) expect([...gearAt(turn)]).toEqual(icon);
});

test('between its rests the gear turns a little with every step and keeps its size', () => {
  const rest = gearAt(0);
  let last = rest;
  for (let step = 1; step < 12; step++) {
    const turned = gearAt((step / 12) * (Math.PI / 2));
    expect(turned).not.toEqual(last);
    expect(Math.abs(total(turned) - total(rest))).toBeLessThan(total(rest) * 0.05);
    last = turned;
  }
});

test.each([
  ['turns from frame to frame', false],
  ['changes at once when motion is reduced', true],
])('a press %s', (_, reduced) => {
  const frames = vi.fn(() => 1);
  vi.stubGlobal('matchMedia', () => ({ matches: reduced }));
  vi.stubGlobal('requestAnimationFrame', frames);
  function Harness() {
    const [open, setOpen] = useState(false);
    return <MemoryGear open={open} onToggle={() => setOpen((was) => !was)} />;
  }
  render(<Harness />);
  const gear = screen.getByRole('button', { name: '记忆设置' });
  expect(frames).not.toHaveBeenCalled();
  fireEvent.click(gear);
  expect(gear.getAttribute('aria-expanded')).toBe('true');
  expect(frames).toHaveBeenCalledTimes(reduced ? 0 : 1);
});
