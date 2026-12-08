import { execFileSync } from 'node:child_process';
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { sha256File } from './release/layout.mjs';
import { stageEmbeddingCrt } from './release/vc-runtime.mjs';

const root = resolve(import.meta.dirname, '..');
const directory = join(root, 'target/memory-embedding-candidates/release');
const file = 'aura-memory-embedding-worker.exe';
const manifest = JSON.parse(
  await readFile(join(root, 'resources/component-manifest.example.json'), 'utf8'),
);
const component = manifest.components.find(
  (item) => item.component_id === 'aura-memory-embedding-worker',
);
if (!component) throw new Error('the release manifest has no embedding worker');
await mkdir(directory, { recursive: true });
await copyFile(join(root, 'target/release', file), join(directory, file));
const hash = await sha256File(join(directory, file));
const crt = await stageEmbeddingCrt(directory, sha256File);
manifest.build_commit = execFileSync('git', ['rev-parse', 'HEAD'], {
  cwd: root,
  encoding: 'utf8',
}).trim();
manifest.components = [
  { ...component, content_hash: { algorithm: 'sha256', hex: hash } },
  ...crt.map(({ component, version, hash }) => ({
    component_id: component.id,
    kind: component.kind,
    version,
    relative_path: component.path,
    content_hash: { algorithm: 'sha256', hex: hash },
    protocol_version: null,
  })),
];
await writeFile(
  join(directory, 'component-manifest.json'),
  JSON.stringify(manifest, null, 2) + '\n',
);
console.log(JSON.stringify({ path: directory, worker_sha256: hash, crt_version: crt[0].version }));
