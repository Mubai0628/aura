import type { Page } from '@playwright/test';
import { execFile } from 'node:child_process';
import { DatabaseSync } from 'node:sqlite';
import { mkdir, readdir, realpath, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, sep, basename, dirname } from 'node:path';
import { promisify } from 'node:util';
import assert from 'node:assert/strict';

export async function overview(page: Page) {
  return page.evaluate(async () => {
    const result = await window.aura.v1.storage!.checkpoints({
      view: { scope: 'projects' },
      offset: 0,
    });
    if (!result.ok) throw Error(result.error.code);
    return result.value;
  });
}

export async function prepare(root: string, workspace: string) {
  const image = process.env.AURA_GIT_TEST_BINARY ?? 'C:/Program Files/Git/cmd/git.exe';
  const global = join(root, 'global.cfg');
  const system = join(root, 'system.cfg');
  const profile = join(root, 'profile.json');
  await mkdir(workspace);
  await writeFile(global, '[core]\nautocrlf = false\n');
  await writeFile(system, '');
  await writeFile(
    profile,
    JSON.stringify({ global_config: global, system_config: system, git_path: image }),
  );
  const git = (args: string[]) =>
    promisify(execFile)(image, args, {
      cwd: workspace,
      windowsHide: true,
      env: {
        ...Object.fromEntries(
          Object.entries(process.env).filter(([key]) => !key.toUpperCase().startsWith('GIT_')),
        ),
        HOME: root,
        XDG_CONFIG_HOME: root,
        GIT_CONFIG_GLOBAL: global,
        GIT_CONFIG_SYSTEM: system,
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_TERMINAL_PROMPT: '0',
      },
    });
  await git(['init', '--initial-branch=main']);
  const kept = join(workspace, 'personal.txt');
  await writeFile(kept, 'staged draft\n');
  await git(['add', '--', 'personal.txt']);
  await writeFile(kept, 'unstaged edits\n');
  return { profile, kept, git };
}

async function fixtureFile(root: string, folder: string, name: string) {
  const safeRoot = await realpath(root);
  assert.equal(dirname(safeRoot), await realpath(tmpdir()));
  assert.ok(basename(safeRoot).startsWith('aura-git-test-'));
  const local = join(root, 'Local');
  const names = (await readdir(local, { recursive: true })).filter((p) =>
    p.endsWith(sep + folder + sep + name),
  );
  assert.equal(names.length, 1);
  const file = await realpath(join(local, names[0]!));
  assert.ok(file.startsWith(safeRoot + sep));
  return file;
}

export async function fixtureIndex(root: string) {
  const file = await fixtureFile(root, 'task-checkpoints', 'snapshots.sqlite3');
  const index = new DatabaseSync(file, { timeout: 5000 });
  assert.equal(index.prepare('PRAGMA application_id').get()?.application_id, 1096110675);
  return index;
}

// Add a separate simulated terminal command in the isolated journal, using the
// test run's registry and an existing fixture artifact for the foreign keys.
// No real command or mutation of an immutable file receipt is needed.
export async function interruptFixtureCommand(root: string, run: string) {
  const file = await fixtureFile(root, 'v2-execution', 'aura-v2.db');
  const db = new DatabaseSync(file, { timeout: 5000 });
  try {
    db.exec('BEGIN IMMEDIATE');
    const ref = db
      .prepare(
        `
      SELECT b.session_id, b.registry_snapshot_id, r.receipt_artifact_id
      FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
      JOIN operations o ON o.id=c.operation_id JOIN execution_results r ON r.operation_id=o.id
      WHERE json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?
        AND o.kind='fs.write' AND o.state='succeeded' LIMIT 1`,
      )
      .get(run);
    assert.ok(ref);
    const { session_id, registry_snapshot_id, receipt_artifact_id } = ref;
    assert.ok(
      typeof session_id === 'string' &&
        typeof registry_snapshot_id === 'string' &&
        typeof receipt_artifact_id === 'string',
    );
    const op = 'sop_00000000000000000000000001';
    const batch = 'tbt_00000000000000000000000001';
    const call = 'tcl_00000000000000000000000001';
    const at = new Date().toISOString();
    const identity = { batch: { invocation_identity: { agent_run_id: run } } };
    db.prepare("INSERT INTO tool_batches VALUES(?,?,?,'completed',1,?)").run(
      batch,
      session_id,
      registry_snapshot_id,
      JSON.stringify(identity),
    );
    db.prepare(
      "INSERT INTO operations VALUES(?,'execution','shell.powershell','fixture',1,'{}',1,'unknown',?,?)",
    ).run(op, at, at);
    db.prepare("INSERT INTO tool_calls VALUES(?,?,1,?,'{}')").run(call, batch, op);
    db.prepare("INSERT INTO execution_attempts VALUES(?,1,'fixture','terminal',1,'{}')").run(op);
    const unknown = JSON.stringify('unknown');
    db.prepare("INSERT INTO execution_results VALUES(?,1,?,?,?,'{}')").run(
      op,
      unknown,
      unknown,
      receipt_artifact_id,
    );
    db.exec('COMMIT');
  } finally {
    db.close();
  }
}
