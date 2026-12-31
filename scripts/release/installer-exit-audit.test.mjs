import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import test from 'node:test';
import { compare, snapshot } from './installer-exit-audit.mjs';

const namespace = 'aura.desktop.test.exit-fixture';

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'aura-audit-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const part of [
    'install',
    'audit/settings',
    'audit/vaults',
    'audit/memories',
    'moved/data/data/v2-execution',
  ])
    mkdirSync(join(root, part), { recursive: true });
  const put = (name, value) => writeFileSync(join(root, name), JSON.stringify(value));
  put('install/aura-install.v1.json', { namespace });
  put('install/active.json', {
    active: '0.4.3',
    pending: null,
    previous: null,
    release_descriptor: { bundle_namespace: namespace },
    data_location: join(root, 'moved'),
  });
  put('moved/aura-data.v1.json', { namespace });
  put('audit/settings/user.json', { language: 'zh' });
  put('audit/memories/one.md', 'synthetic-memory');
  const sql = (name, statements) => {
    const db = new DatabaseSync(join(root, name));
    try {
      db.exec(statements);
    } finally {
      db.close();
    }
  };
  sql(
    'moved/data/data/aura.db',
    `
    CREATE TABLE sessions(session_id,workspace_id,title,state);
    INSERT INTO sessions VALUES('s','w','synthetic-conversation','open');
    CREATE TABLE credential_records(credential_id,state,credential_ref,credential_binding_fingerprint,bundle_namespace_key);
    INSERT INTO credential_records VALUES('k','configured','synthetic-reference','test','fixture');
  `,
  );
  sql(
    'audit/vaults/project.db',
    `
    CREATE TABLE memory_vaults(vault_id,scope,workspace_id,root_identity_json);
    INSERT INTO memory_vaults VALUES('v','project','w','{}');
    CREATE TABLE memory_entries(relative_path,memory_id,content_hash,body_hash);
    INSERT INTO memory_entries VALUES('one.md','m','content','body');
  `,
  );
  const store = 'moved/data/data/v2-execution/aura-v2.db';
  sql(
    store,
    `
    CREATE TABLE sessions(id,workspace_id,title,state);
    CREATE TABLE turn_tasks(id,session_id,state);
    CREATE TABLE agent_runs(id,turn_task_id,state);
    CREATE TABLE model_steps(id,agent_run_id,ordinal,state);
    CREATE TABLE approval_requests(id,state);
    CREATE TABLE execution_attempts(operation_id,ordinal,state);
    CREATE TABLE execution_results(operation_id,ordinal,outcome,side_effect,receipt_artifact_id);
    CREATE TABLE authorization_grants(id,revoked,consumed);
    CREATE TABLE credential_records(id,owner_id,state,binding_hash);
    CREATE TABLE events(sequence,owner,kind,payload);
    INSERT INTO events VALUES(1,'s','agent.inbox','{"paused":true,"messages":["synthetic-queue"]}');
    CREATE TABLE artifacts(id,object_hash);
    INSERT INTO artifacts VALUES('a','hash');
    CREATE TABLE artifact_objects(hash,bytes);
    INSERT INTO artifact_objects VALUES('hash',X'010203');
    CREATE TABLE artifact_owners(artifact_id,owner);
    INSERT INTO artifact_owners VALUES('a','agent-user:s');
  `,
  );
  return { root, put, change: (statement) => sql(store, statement) };
}

test('offline evidence rejects production and mismatched ownership', (t) => {
  const { root, put } = fixture(t);
  put('moved/aura-data.v1.json', { namespace: namespace + '-other' });
  assert.throws(() => snapshot(root), /wrong data owner/u);
  put('install/aura-install.v1.json', { namespace: 'aura.desktop.production' });
  assert.throws(() => snapshot(root), /isolated test namespace/u);
});

test('offline evidence detects a changed attachment even if its recorded digest is stale', (t) => {
  const { root, change } = fixture(t);
  const before = snapshot(root);
  assert.ok(!JSON.stringify(before).includes('synthetic-'));
  compare(before, snapshot(root), '0.4.3', null);
  change("UPDATE artifact_objects SET bytes=X'010204'");
  assert.throws(() => compare(before, snapshot(root), '0.4.3', null), /saved data changed/u);
});
