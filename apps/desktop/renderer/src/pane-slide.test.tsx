import { cleanup, render } from '@testing-library/react';
import { useRef } from 'react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { usePaneSlide, type Pane } from './pane-slide';

const ROOM = 1000;
const beside: Pane = { place: 'beside', width: 300, column: true, divider: true };
const over: Pane = { ...beside, place: 'over' };
const closed: Pane = { place: 'closed', width: 300, column: false, divider: false };

let moves: { element: Element; from: number; to: number }[] = [];

function Area({ pane }: { pane: Pane }) {
  const area = useRef<HTMLDivElement>(null);
  usePaneSlide(area, 'right', pane);
  return (
    <div ref={area}>
      <section className="conversation-column" />
      <div className="right-panel-resizer" />
      <div className="right-pane-slot" />
    </div>
  );
}

const moveOf = (name: string) => {
  const found = moves.find(({ element }) => element.classList.contains(name));
  return found && [found.from, found.to];
};

beforeEach(() => {
  moves = [];
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(ROOM);
  Element.prototype.animate = function (this: Element, frames) {
    const [from, to] = (frames as { transform: string }[]).map(({ transform }) =>
      Number(/translateX\((.+)px\)/u.exec(transform)![1]),
    );
    moves.push({ element: this, from: from!, to: to! });
    return { cancel: vi.fn(), onfinish: null } as unknown as Animation;
  };
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  delete (Element.prototype as Partial<Element>).animate;
});

test('a pane filling the area comes from its own side, its line with it', () => {
  const view = render(<Area pane={beside} />);
  view.rerender(<Area pane={over} />);
  // It is laid out over the whole area and starts where its inner edge was.
  expect(moveOf('right-pane-slot')).toEqual([700, 0]);
  // The line is laid out beside the pane's column and ends at the area's far side.
  expect(moveOf('right-panel-resizer')).toEqual([0, -700]);
  expect(moveOf('conversation-column')).toBeUndefined();
});

test('coming back, the pane starts at the far side with its line', () => {
  const view = render(<Area pane={over} />);
  view.rerender(<Area pane={beside} />);
  expect(moveOf('right-pane-slot')).toEqual([-700, 0]);
  expect(moveOf('right-panel-resizer')).toEqual([-700, 0]);
});

test('a pane and its line leave and arrive over the same distance', () => {
  const view = render(<Area pane={beside} />);
  view.rerender(<Area pane={closed} />);
  expect(moveOf('right-pane-slot')).toEqual([0, 308]);
  expect(moveOf('right-panel-resizer')).toEqual([0, 308]);
  expect(view.container.querySelector('.right-pane-slot')).toHaveProperty('dataset.leaving', '');
  moves = [];
  view.rerender(<Area pane={beside} />);
  expect(moveOf('right-pane-slot')).toEqual([308, 0]);
  expect(moveOf('right-panel-resizer')).toEqual([308, 0]);
});
