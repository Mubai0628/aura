import { expect, test } from 'vitest';
import { Pull } from './pull';
import type { Point } from './stage';
import { Web } from './web';

// Four groups around a large ball each; 5–13 and 12–18 tie three of the groups together.
const BALLS: [x: number, y: number, r: number][] = [
  ...([
    [190, 170, 22],
    [130, 120, 12],
    [115, 190, 13],
    [170, 245, 12],
  ] as const),
  ...([
    [245, 120, 15],
    [255, 205, 13],
    [185, 95, 12],
    [430, 130, 24],
  ] as const),
  ...([
    [370, 80, 12],
    [440, 60, 13],
    [505, 90, 15],
    [510, 165, 12],
  ] as const),
  ...([
    [440, 205, 13],
    [365, 170, 12],
    [320, 310, 20],
    [250, 300, 12],
  ] as const),
  ...([
    [270, 355, 12],
    [345, 365, 13],
    [395, 325, 12],
    [590, 280, 15],
  ] as const),
  ...([
    [555, 335, 12],
    [625, 340, 12],
    [600, 215, 12],
  ] as const),
].map(([x, y, r]) => [x * 1.5, y * 1.5, r]);
const LINES = [
  ...([
    [0, 1],
    [0, 2],
    [0, 3],
    [0, 4],
    [0, 5],
    [1, 6],
    [4, 6],
  ] as const),
  ...([
    [7, 8],
    [7, 9],
    [7, 10],
    [7, 11],
    [7, 12],
    [7, 13],
    [9, 10],
  ] as const),
  ...([
    [14, 15],
    [14, 16],
    [14, 17],
    [14, 18],
    [19, 20],
    [19, 21],
    [19, 22],
  ] as const),
  ...([
    [5, 13],
    [12, 18],
  ] as const),
];
const START: Point[] = BALLS.map(([x, y]) => ({ x, y }));

const apart = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);
const lengthOf = ([a, b]: readonly [number, number]) => apart(START[a]!, START[b]!);

function web(at: readonly Point[] = START, fixed: readonly number[] = []): Web {
  const near = BALLS.map((_, i) =>
    LINES.filter((line) => (line as readonly number[]).includes(i)).map((line) => ({
      to: line[0] === i ? line[1] : line[0],
      length: lengthOf(line),
      loose: 1,
    })),
  );
  return new Web(
    BALLS.map(([, , r], i) => ({ rest: at[i]!, r, fixed: fixed.includes(i) })),
    near,
  );
}

/** Half a second of dragging by `by`, then a moment at the end of it. */
function drag(pull: Pull, by: Point): void {
  const { x, y } = pull.grip;
  for (let n = 1; n <= 50; n++) {
    const t = Math.min(1, n / 30);
    pull.move({ x: x + by.x * t, y: y + by.y * t });
    pull.advance(1 / 60);
  }
}

const after = (at: readonly Point[], rests: ReadonlyMap<number, Point>) =>
  at.map((was, i) => rests.get(i) ?? was);

test('a ball at its farthest stretches further, comes back, and more pulls get no further', () => {
  for (const [held, by] of [
    [7, { x: 500, y: -300 }],
    [0, { x: -600, y: 0 }],
    [14, { x: 0, y: 600 }],
    [4, { x: 100, y: -600 }],
  ] as const) {
    let at = START;
    const ends: Point[] = [];
    for (let n = 0; n < 6; n++) {
      const pull = new Pull(web(at), held);
      const hand = { x: START[held]!.x + by.x, y: START[held]!.y + by.y };
      drag(pull, { x: hand.x - at[held]!.x, y: hand.y - at[held]!.y });
      const { x, y } = pull.places.get(held)!;
      at = after(at, pull.drop());
      expect(apart(at[held]!, hand) - apart({ x, y }, hand)).toBeGreaterThan(15);
      ends.push(at[held]!);
    }
    for (const end of ends) expect(apart(end, ends[0]!)).toBeLessThan(8);
    for (const line of LINES) {
      const now = apart(at[line[0]]!, at[line[1]]!) / lengthOf(line);
      expect(now, `${held}: ${line}`).toBeLessThan(1.25);
    }
  }
});

test('a place within reach is reached in one drag, and the ball stays exactly there', () => {
  const pull = new Pull(web(), 7);
  drag(pull, { x: 60, y: -40 });
  const rest = pull.drop().get(7)!;
  expect(apart(rest, { x: START[7]!.x + 60, y: START[7]!.y - 40 })).toBeLessThan(0.5);
});

test('balls in front of a dragged ball end up behind it', () => {
  const pull = new Pull(web(), 19);
  const ahead = () =>
    [20, 21, 22].filter((i) => pull.places.get(i)!.x > pull.places.get(19)!.x).length;
  expect(ahead()).toBe(2);
  drag(pull, { x: 700, y: 0 });
  expect(ahead()).toBe(0);
});

test('only what is linked goes along, a fixed ball never', () => {
  const pull = new Pull(web(START, [9]), 7);
  drag(pull, { x: 150, y: 60 });
  const rests = pull.drop();
  expect([...rests.keys()].some((i) => i !== 7)).toBe(true);
  for (const i of [9, 19, 20, 21, 22]) expect(rests.has(i)).toBe(false);
  const far = [...rests].filter(([i, rest]) => apart(rest, START[i]!) > 20);
  expect(far.length).toBeLessThan(12);
});

test('a light ball does not move a heavy one', () => {
  const pull = new Pull(web(), 11);
  drag(pull, { x: 500, y: 300 });
  const rests = pull.drop();
  expect(rests.has(7)).toBe(false);
  expect(apart(rests.get(11)!, START[7]!)).toBeLessThan(lengthOf([7, 11]) * 1.21);
});

test('what a ball is dropped on gives way', () => {
  const pull = new Pull(web(), 22);
  const [from, to] = [START[22]!, START[11]!];
  // Its own group follows, so nothing holds it back.
  drag(pull, { x: to.x + 5 - from.x, y: to.y - from.y });
  const at = after(START, pull.drop());
  at.forEach((a, i) =>
    at.forEach((b, j) => {
      if (i < j) expect(apart(a, b)).toBeGreaterThan(BALLS[i]![2] + BALLS[j]![2]);
    }),
  );
});

test('the movement ends where the drop said it would', () => {
  const pull = new Pull(web(), 7);
  drag(pull, { x: 400, y: -200 });
  const rests = pull.drop();
  let before = { ...pull.places.get(7)! };
  let frames = 0;
  while (pull.advance(1 / 60) && frames++ < 400) {
    const now = { ...pull.places.get(7)! };
    expect(apart(now, before)).toBeLessThan(40);
    before = now;
  }
  expect(frames).toBeGreaterThan(10);
  expect(frames).toBeLessThan(200);
  expect(apart(before, rests.get(7)!)).toBeLessThan(1);
  for (const [i, rest] of rests) expect(pull.places.get(i)).toMatchObject(rest);
});

test('a drag broken off puts everything back', () => {
  const pull = new Pull(web(), 7);
  drag(pull, { x: 300, y: -200 });
  pull.cancel();
  for (let n = 0; n < 400 && pull.advance(1 / 60); n++);
  for (const [i, { x, y }] of pull.places) expect({ x, y }).toEqual(START[i]);
});

test('a ball caught on its way back does not jump in the hand', () => {
  const first = new Pull(web(), 7);
  drag(first, { x: 600, y: -300 });
  const at = after(START, first.drop());
  first.advance(1 / 60);
  first.advance(1 / 60);
  const caught = { ...first.places.get(7)! };
  expect(apart(caught, at[7]!)).toBeGreaterThan(10);
  const second = new Pull(web(at), 7, first.places);
  second.move(second.grip);
  second.advance(1 / 60);
  expect(apart(second.places.get(7)!, caught)).toBeLessThan(2);
});

test('a short drag among lines that are off their length moves no others', () => {
  // As places dragged before there was any pull may be.
  const at = START.map((p, i) => (i === 10 ? { x: p.x + 160, y: p.y - 60 } : p));
  const pull = new Pull(web(at), 7);
  drag(pull, { x: 3, y: 0 });
  const rests = pull.drop();
  for (const [i, rest] of rests) expect(apart(rest, at[i]!)).toBeLessThan(12);
});

test('in a large picture only the neighbourhood takes part', () => {
  const side = 100;
  const balls = Array.from({ length: side * side }, (_, i) => ({
    rest: { x: (i % side) * 110, y: Math.floor(i / side) * 110 },
    ...{ r: 14, fixed: false },
  }));
  const near = balls.map((_, i) =>
    [i % side ? i - 1 : -1, (i + 1) % side ? i + 1 : -1, i - side, i + side]
      .filter((to) => to >= 0 && to < balls.length)
      .map((to) => ({ to, length: 110, loose: 1 })),
  );
  const pull = new Pull(new Web(balls, near), 5050);
  drag(pull, { x: 300, y: 100 });
  expect(pull.drop().size).toBeLessThan(150);
  expect(pull.places.size).toBeLessThan(400);
});

test('a pre-compressed link dragged rapidly does not snap together on the first frames', () => {
  const at = START.map((p, i) => (i === 8 ? { x: p.x - 40, y: p.y } : p));
  const pull = new Pull(web(at), 7);
  const startDist = apart(at[7]!, at[8]!);
  const { x, y } = pull.grip;
  // Drag faster than 60 px/s to engage SOFT mode immediately.
  pull.move({ x: x + 12, y });
  pull.advance(1 / 60);
  const afterOne = apart(pull.places.get(7)!, pull.places.get(8)!);
  // No sudden impulse slamming the pre-compressed pair closer together or flinging them away.
  expect(Math.abs(afterOne - startDist)).toBeLessThan(18);
  expect(Math.hypot(pull.places.get(8)!.vx, pull.places.get(8)!.vy)).toBeLessThan(200);
});

test('brushing past an unlinked bystander returns it without waking its own neighbours', () => {
  const pull = new Pull(web(), 22);
  // Push ball 22 across the space beside unlinked ball 11 without parking directly on top of it.
  const { x, y } = pull.grip;
  const from = START[22]!;
  const pass = START[11]!;
  const beyond = { x: pass.x - 160, y: pass.y - 120 };
  for (let n = 1; n <= 40; n++) {
    const t = n / 40;
    const goal =
      t < 0.5
        ? { x: pass.x + 18, y: pass.y + 8 }
        : { x: from.x + (beyond.x - from.x) * t, y: from.y + (beyond.y - from.y) * t };
    pull.move({ x: x + goal.x - from.x, y: y + goal.y - from.y });
    pull.advance(1 / 60);
  }
  const rests = pull.drop();
  // Bystander 11 is not linked to 22 and is clear of 22's final drop spot, so it stays home.
  expect(rests.has(11)).toBe(false);
  // And none of 11's own subgraph neighbours should have been detached or moved.
  for (const i of [7, 8, 9, 10, 12, 13]) expect(rests.has(i)).toBe(false);
});

test('a gentle hub drag stays bounded in speed and blast radius', () => {
  const pull = new Pull(web(), 7);
  const { x, y } = pull.grip;
  let peakSpeed = 0;
  for (let n = 1; n <= 30; n++) {
    const t = n / 30;
    pull.move({ x: x + 120 * t, y: y - 40 * t });
    pull.advance(1 / 60);
    for (const [i, body] of pull.places) {
      if (i === 7) continue;
      peakSpeed = Math.max(peakSpeed, Math.hypot(body.vx, body.vy));
    }
  }
  expect(peakSpeed).toBeLessThan(701);
  const rests = pull.drop();
  expect(rests.size).toBeLessThan(12);
});
