// Offline comparison of a deliberately small, moved test installation. No shell, registry,
// process control, user profile lookup or access to the credential store.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { pathToFileURL } from 'node:url';

const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');
const digest = (value) => hash(JSON.stringify(value));
const text = (file) => JSON.parse(readFileSync(file, 'utf8'));

function inside(root, ...parts) {
  let current = root;
  for (const part of parts) {
    assert.ok(
      part && !/[\\/:]/u.test(part) && part !== '.' && part !== '..',
      'invalid fixture path',
    );
    current = join(current, part);
    const info = lstatSync(current);
    assert.ok(
      !info.isSymbolicLink() && (info.isDirectory() || (info.isFile() && info.nlink === 1)),
      'links and devices are not fixtures',
    );
    assert.equal(
      relative(root, realpathSync(current)),
      relative(root, current),
      'fixture location changed',
    );
  }
  return current;
}

function rows(db, sql) {
  const hasher = createHash('sha256');
  let count = 0;
  for (const row of db.prepare(sql).iterate()) {
    hasher.update(
      JSON.stringify(row, (_name, value) => (value instanceof Uint8Array ? hash(value) : value)),
    );
    hasher.update('\n');
    count++;
  }
  return { count, digest: hasher.digest('hex') };
}

function database(file, inspect) {
  for (const suffix of ['-wal', '-journal']) {
    const side = file + suffix;
    assert.ok(
      !existsSync(side) || lstatSync(side).size === 0,
      'wait for the test writer to checkpoint',
    );
  }
  const db = new DatabaseSync(file, { readOnly: true, allowExtension: false });
  try {
    db.exec('PRAGMA trusted_schema=OFF; PRAGMA query_only=ON');
    assert.equal(
      db.prepare('PRAGMA integrity_check').get().integrity_check,
      'ok',
      'SQLite integrity check failed',
    );
    assert.equal(db.prepare('PRAGMA foreign_key_check').get(), undefined, 'foreign key mismatch');
    return inspect(db);
  } finally {
    db.close();
  }
}

const primary = (db) => ({
  sessions: rows(
    db,
    'SELECT session_id, workspace_id, title, state FROM sessions ORDER BY session_id',
  ),
  credentials: rows(
    db,
    'SELECT credential_id, state, credential_ref, credential_binding_fingerprint, bundle_namespace_key FROM credential_records ORDER BY credential_id',
  ),
});
const execution = (db) => ({
  sessions: rows(db, 'SELECT id, workspace_id, title, state FROM sessions ORDER BY id'),
  turns: rows(db, 'SELECT id, session_id, state FROM turn_tasks ORDER BY id'),
  runs: rows(db, 'SELECT id, turn_task_id, state FROM agent_runs ORDER BY id'),
  steps: rows(db, 'SELECT id, agent_run_id, ordinal, state FROM model_steps ORDER BY id'),
  approvals: rows(db, 'SELECT id, state FROM approval_requests ORDER BY id'),
  attempts: rows(
    db,
    'SELECT operation_id, ordinal, state FROM execution_attempts ORDER BY operation_id, ordinal',
  ),
  results: rows(
    db,
    'SELECT operation_id, ordinal, outcome, side_effect, receipt_artifact_id FROM execution_results ORDER BY operation_id, ordinal',
  ),
  grants: rows(db, 'SELECT id, revoked, consumed FROM authorization_grants ORDER BY id'),
  credentials: rows(
    db,
    'SELECT id, owner_id, state, binding_hash FROM credential_records ORDER BY id',
  ),
  queue: rows(
    db,
    `SELECT owner, json_extract(payload,'$.messages') AS messages, json_extract(payload,'$.paused') AS paused
    FROM events WHERE sequence IN (SELECT max(sequence) FROM events WHERE kind='agent.inbox' GROUP BY owner)
    AND json_array_length(payload,'$.messages')>0 ORDER BY owner`,
  ),
  attachments: rows(
    db,
    `SELECT a.id, r.owner, a.object_hash, o.bytes
    FROM artifacts a JOIN artifact_owners r ON a.id=r.artifact_id JOIN artifact_objects o ON a.object_hash=o.hash
    WHERE r.owner LIKE 'agent-user:%' ORDER BY a.id, r.owner`,
  ),
});

function files(root, path, filter, visit) {
  const result = [];
  for (const name of readdirSync(inside(root, ...path)).sort()) {
    const child = [...path, name];
    const file = inside(root, ...child);
    if (lstatSync(file).isDirectory()) result.push(...files(root, child, filter, visit));
    else if (filter(name)) result.push({ key: digest(child), value: visit(file) });
  }
  return result;
}

export function snapshot(path) {
  const root = realpathSync(resolve(path));
  const installed = text(inside(root, 'install', 'aura-install.v1.json'));
  const namespace = installed.namespace;
  assert.match(
    namespace,
    /^aura\.desktop\.test\.exit-[a-z0-9-]{1,50}$/u,
    'isolated test namespace required',
  );
  const state = text(inside(root, 'install', 'active.json'));
  assert.equal(state.release_descriptor.bundle_namespace, namespace, 'wrong installation');
  assert.equal(state.pending, null, 'trial is not settled');
  assert.equal(
    relative(inside(root, 'moved'), resolve(state.data_location)),
    '',
    'unexpected data root',
  );
  const moved = text(inside(root, 'moved', 'aura-data.v1.json'));
  assert.equal(moved.namespace, namespace, 'wrong data owner');
  const store = ['moved', 'data', 'data'];
  const data = {
    primary: database(inside(root, ...store, 'aura.db'), primary),
    execution: database(inside(root, ...store, 'v2-execution', 'aura-v2.db'), execution),
    settings: files(
      root,
      ['audit', 'settings'],
      (name) => name.endsWith('.json'),
      (file) => hash(readFileSync(file)),
    ),
    vaults: files(
      root,
      ['audit', 'vaults'],
      (name) => name.endsWith('.db'),
      (file) =>
        database(file, (db) => ({
          owner: rows(
            db,
            'SELECT vault_id, scope, workspace_id, root_identity_json FROM memory_vaults ORDER BY vault_id',
          ),
          memories: rows(
            db,
            'SELECT memory_id, content_hash, body_hash FROM memory_entries ORDER BY relative_path',
          ),
        })),
    ),
    bodies: files(
      root,
      ['audit', 'memories'],
      (name) => name.endsWith('.md'),
      (file) => hash(readFileSync(file)),
    ),
  };
  assert.ok(
    data.primary.sessions.count && data.execution.attachments.count && data.execution.queue.count,
    'seed a conversation, attachment and paused queue before taking evidence',
  );
  assert.ok(
    data.settings.length &&
      data.bodies.length &&
      data.vaults.some(({ value }) => value.owner.count && value.memories.count),
    'settings and a populated vault are required',
  );
  return {
    namespace,
    active: state.active,
    previous: state.previous,
    pointer: digest(state),
    data,
  };
}

export function compare(before, after, active, previous) {
  assert.equal(after.namespace, before.namespace, 'installation changed');
  assert.equal(after.active, active, 'unexpected active version');
  assert.equal(after.previous, previous, 'unexpected previous version');
  const changed = [];
  for (const field of Object.keys(after.data)) {
    if (digest(before.data[field]) !== digest(after.data[field])) changed.push(field);
  }
  assert.deepEqual(changed, [], 'saved data changed');
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const [action, path, baseline, version, previous] = process.argv.slice(2);
  assert.ok(
    path && ['snapshot', 'compare'].includes(action),
    'expected snapshot <fixture> or compare <fixture> <before.json> <active> <previous|none>',
  );
  const report = snapshot(path);
  if (action === 'compare') {
    assert.ok(baseline && version && previous);
    compare(text(baseline), report, version, previous === 'none' ? null : previous);
  }
  console.log(JSON.stringify(report, null, 2));
}
