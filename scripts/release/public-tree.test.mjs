import assert from 'node:assert/strict';
import { test } from 'node:test';
import { TRANSFORMS, selectPublicFiles } from './public-tree.mjs';

test('the private documentation archive stays out of the public tree, including overlays', () => {
  const archive = ['docs', 'archive', 'plans', 'old.md'].join('/');
  const guide = 'docs/user/example.md';
  const files = selectPublicFiles([
    [`public/${guide}`, 'published guide'],
    [guide, 'source guide'],
    [archive, 'archived plan'],
    [`public/${archive}`, 'misplaced overlay'],
    [`public/${archive.toUpperCase()}`, 'alternate casing'],
    ['public/README.md', 'public home'],
  ]);
  assert.deepEqual(
    [...files],
    [
      [guide, 'published guide'],
      ['README.md', 'public home'],
    ],
  );
});

test('the exported size baseline keeps the ceilings of exported files and the crate ceilings', () => {
  const baseline = {
    adopted_on: '2026-10-10',
    metric: 'physical lines',
    deferred_cleanup: 'later',
    crate_ceilings: {
      adopted_on: '2026-10-29',
      metric: 'production lines',
      ceilings: { 'crates/aura-core': 100 },
    },
    ceilings: { 'crates/a/src/lib.rs': 1200, 'crates/private/src/lib.rs': 1300 },
  };
  const exported = new Set(['crates/a/src/lib.rs']);
  const text = TRANSFORMS['scripts/architecture/file-size-baseline.json'](
    JSON.stringify(baseline),
    exported,
  );
  assert.deepEqual(JSON.parse(text), {
    metric: 'physical lines',
    crate_ceilings: baseline.crate_ceilings,
    ceilings: { 'crates/a/src/lib.rs': 1200 },
  });
});
