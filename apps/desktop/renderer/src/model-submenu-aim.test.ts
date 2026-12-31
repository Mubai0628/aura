import { expect, test } from 'vitest';
import { isAimingAtSubmenu, pointInTriangle, submenuAimTriangle } from './model-submenu-aim';

test('pointInTriangle handles interior, boundary, outside, and degenerate cases', () => {
  const a = { x: 100, y: 100 };
  const b = { x: 0, y: 0 };
  const c = { x: 0, y: 200 };
  expect(pointInTriangle({ x: 50, y: 100 }, a, b, c)).toBe(true);
  expect(pointInTriangle({ x: 0, y: 100 }, a, b, c)).toBe(true);
  expect(pointInTriangle({ x: 100, y: 50 }, a, b, c)).toBe(false);
  expect(pointInTriangle({ x: 50, y: 50 }, { x: 0, y: 0 }, { x: 10, y: 0 }, { x: 20, y: 0 })).toBe(
    false,
  );
});

test('left-side tall submenu keeps diagonal path toward top or bottom inside obtuse aim cone', () => {
  const submenu = { left: 220, right: 500, top: 200, bottom: 560 };
  const anchor = { x: 600, y: 500 };

  // Diagonal up-left across sibling rows toward GPT-4.1 stays inside the safe cone.
  expect(isAimingAtSubmenu(anchor, anchor, { x: 560, y: 450 }, submenu, 'left')).toBe(true);
  expect(isAimingAtSubmenu(anchor, { x: 560, y: 450 }, { x: 520, y: 380 }, submenu, 'left')).toBe(
    true,
  );
  // Diagonal down-left toward bottom corner also stays inside the safe cone.
  expect(isAimingAtSubmenu(anchor, anchor, { x: 550, y: 530 }, submenu, 'left')).toBe(true);

  // Straight vertical movement switches immediately.
  expect(isAimingAtSubmenu(anchor, anchor, { x: 600, y: 450 }, submenu, 'left')).toBe(false);

  // Moving back right (away from the submenu) releases the lock.
  expect(isAimingAtSubmenu(anchor, { x: 560, y: 450 }, { x: 575, y: 430 }, submenu, 'left')).toBe(
    false,
  );

  // Far above the cone exits the lock.
  expect(isAimingAtSubmenu(anchor, anchor, { x: 560, y: 200 }, submenu, 'left')).toBe(false);

  const tri = submenuAimTriangle(anchor, submenu, 'left', 10);
  expect(tri).toEqual([anchor, { x: 500, y: 190 }, { x: 500, y: 570 }]);
});

test('right-side submenu mirrors aim cone and ignores empty submenu rects', () => {
  const submenu = { left: 320, right: 600, top: 220, bottom: 500 };
  const anchor = { x: 240, y: 440 };

  expect(isAimingAtSubmenu(anchor, anchor, { x: 280, y: 360 }, submenu, 'right')).toBe(true);
  expect(isAimingAtSubmenu(anchor, anchor, { x: 240, y: 360 }, submenu, 'right')).toBe(false);
  expect(isAimingAtSubmenu(anchor, { x: 280, y: 360 }, { x: 270, y: 350 }, submenu, 'right')).toBe(
    false,
  );
  expect(
    isAimingAtSubmenu(
      anchor,
      anchor,
      { x: 280, y: 360 },
      { left: 0, right: 0, top: 0, bottom: 0 },
      'right',
    ),
  ).toBe(false);
});
