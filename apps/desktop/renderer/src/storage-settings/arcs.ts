/** Between two slices, and the least a slice is drawn. */
const GAP = 2;

/** Where each slice begins on a ring `round` long and how long it is: one after another, a gap
 *  after each, the smallest still to be seen. One slice alone is the whole ring. */
export function arcs(values: readonly number[], round: number): { from: number; length: number }[] {
  if (values.length === 1) return [{ from: 0, length: round }];
  const total = values.reduce((sum, value) => sum + value, 0);
  const room = round - values.length * GAP;
  const small = values.map((value) => (value / total) * room < GAP);
  const left = room - small.filter(Boolean).length * GAP;
  const rest = values.reduce((sum, value, at) => (small[at] ? sum : sum + value), 0);
  let from = 0;
  return values.map((value, at) => {
    const length = small[at] ? GAP : (value / rest) * left;
    const arc = { from, length };
    from += length + GAP;
    return arc;
  });
}
