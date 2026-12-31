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

test('isolated browser and import harnesses stay local alongside the desktop scripts they call', () => {
  const desktop = (name) => ['apps', 'desktop', 'tests', name].join('/');
  const launcher = (name) => ['crates', 'aura-launcher', 'src', name].join('/');
  const production = launcher('data_backup.rs');
  const unit = launcher('data_backup_tests.rs');
  const ordinary = desktop('memory-import.spec.ts');
  const paths = [
    production,
    unit,
    ordinary,
    launcher('data_backup_browser_tests.rs'),
    desktop('browser-site-controls.spec.mjs'),
    desktop('memory-release-import.spec.mjs'),
  ];
  const exported = selectPublicFiles(paths.map((path) => [path, path]));
  assert.deepEqual([...exported.keys()], [production, unit, ordinary]);

  const paired = '#[cfg(test)]\n#[path = "data_backup_browser_tests.rs"]\nmod browser_tests;\n';
  const remaining = '#[cfg(test)]\n#[path = "data_backup_tests.rs"]\nmod tests;\n';
  for (const eol of ['\n', '\r\n']) {
    const source = ('fn restore() {}\n' + paired + remaining).replaceAll('\n', eol);
    assert.equal(
      TRANSFORMS[production](source, new Set(exported.keys())),
      ('fn restore() {}\n' + remaining).replaceAll('\n', eol),
    );
  }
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
