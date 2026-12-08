import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { COMPONENTS, compareVersions, encodeCrockford, releaseBundleId } from './layout.mjs';
import { DEVELOPMENT_OUTPUTS } from '../execution-images.mjs';
import { SHIPPED, bundledData } from './notices.mjs';

/** The kinds 0.4.0 and the versions before it read. */
const INSTALLED_KINDS = [
  'launcher',
  'setup',
  'desktop',
  'main_pipe_bridge',
  'core',
  'sandbox_host',
  'egress_proxy',
  'elevated_helper',
  'web_runtime',
  'chromium',
  'plugin_host',
  'chrome_native_host',
  'prompt_bundle',
  'database_schema',
  'ipc_protocol',
];

// An update is unpacked and first started by the installed version's setup program and launcher,
// which refuse a manifest naming a kind they do not know.
test('every component kind is one the manifest contract and the installed programs know', () => {
  for (const component of COMPONENTS)
    assert.ok(INSTALLED_KINDS.includes(component.kind), component.id);
  const schema = JSON.parse(
    readFileSync(
      join(import.meta.dirname, '../../resources/schemas/aura-contracts.schema.json'),
      'utf8',
    ),
  );
  const kinds = schema.$defs.BuildComponentKind.enum;
  for (const component of COMPONENTS) assert.ok(kinds.includes(component.kind), component.id);
  assert.equal(new Set(COMPONENTS.map((component) => component.id)).size, COMPONENTS.length);
});

test('the third-party notices cover every program a release ships', () => {
  const programs = COMPONENTS.filter((component) => component.from === 'binaries').map(
    (component) => component.id,
  );
  assert.deepEqual([...programs].sort(), [...SHIPPED].sort());
});

test('the third-party notices carry the license of the dictionary compiled into Core', () => {
  const license = readFileSync(
    new URL('../../crates/aura-memory-association-core/resources/jieba/LICENSE', import.meta.url),
    'utf8',
  );
  assert.ok(bundledData().some((item) => item.texts.includes(license.trim())));
});

test('the Chrome relay and the desktop host sit in the same folder as Core', () => {
  const folder = (id) => dirname(COMPONENTS.find((component) => component.id === id).path);
  assert.equal(folder('aura-chrome-host'), folder('aura-core'));
  assert.equal(folder('aura-desktop-control'), folder('aura-core'));
});

test('the memory worker is a release component bound to the development output', () => {
  const id = 'aura-memory-embedding-worker';
  const worker = COMPONENTS.find((component) => component.id === id);
  assert.deepEqual(worker, {
    id,
    kind: 'web_runtime',
    path: `${id}.exe`,
    from: 'binaries',
  });
  assert.equal(DEVELOPMENT_OUTPUTS.web_runtime, worker.path);
});

test('versions compare by number, not by text', () => {
  assert.equal(compareVersions('0.1.10', '0.1.9'), 1);
  assert.equal(compareVersions('0.2.0', '0.10.0'), -1);
  assert.equal(compareVersions('1.0.0', '1.0.0'), 0);
});

test('a release identity follows its version, channel and component bytes', () => {
  const hashes = ['a'.repeat(64), 'b'.repeat(64)];
  const first = releaseBundleId('0.1.0', 'Stable', hashes);
  assert.match(first, /^rel_[0-9A-HJKMNP-TV-Z]{26}$/u);
  assert.equal(releaseBundleId('0.1.0', 'Stable', hashes), first);
  assert.notEqual(releaseBundleId('0.1.1', 'Stable', hashes), first);
  assert.notEqual(releaseBundleId('0.1.0', 'Preview', hashes), first);
  assert.notEqual(releaseBundleId('0.1.0', 'Stable', [hashes[1], hashes[0]]), first);
});

test('Crockford base32 encodes 16 bytes in 26 characters', () => {
  assert.equal(encodeCrockford(Buffer.alloc(16)), '0'.repeat(26));
  assert.equal(encodeCrockford(Buffer.alloc(16, 0xff)).length, 26);
});
test('releases carry four manifest-bound VC++ libraries beside the embedding worker', () => {
  const dlls = ['vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll'];
  const workers = COMPONENTS.filter((component) => dlls.includes(component.path));
  assert.deepEqual(workers.map(({ path }) => path).sort(), [...dlls].sort());
  assert.equal(new Set(workers.map(({ id }) => id)).size, dlls.length);
});

test('both E2E and ordinary development build the embedded worker', async () => {
  const { readFile } = await import('node:fs/promises');
  const desktop = JSON.parse(
    await readFile(new URL('../../apps/desktop/package.json', import.meta.url), 'utf8'),
  );
  assert.match(desktop.scripts['dev:prepare'], /-p aura-memory-embedding-worker\b/u);
  const builds = desktop.scripts['test:e2e']
    .split('&&')
    .filter((command) => command.includes('cargo build'));
  assert.equal(builds.length, 2);
  for (const command of builds) assert.match(command, /-p aura-memory-embedding-worker\b/u);
});
