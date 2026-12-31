import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, expect, test } from 'vitest';
import {
  MAX_PERSISTED_TURNS_PER_SESSION,
  isDesktopUiStateCommand,
  readDesktopUiState,
} from '../shared/ui-state.js';
import { DesktopUiStateStore } from './ui-state.js';

const roots: string[] = [];

async function makeTempRoot(): Promise<string> {
  const root = await mkdtemp(join(tmpdir(), 'aura-ui-state-test-'));
  roots.push(root);
  return root;
}

afterEach(async () => {
  while (roots.length > 0) {
    const root = roots.pop()!;
    await rm(root, { recursive: true, force: true });
  }
});

test('persists expanded workspaces (including empty all-collapsed) across store restarts', async () => {
  const root = await makeTempRoot();
  const first = new DesktopUiStateStore(root);
  expect(await first.read()).toEqual({ expandedWorkspaces: null, recentTurnDisclosures: {} });

  await first.setExpandedWorkspaces(['ws_a', 'ws_b', 'ws_a']);
  await first.flush();

  const second = new DesktopUiStateStore(root);
  expect((await second.read()).expandedWorkspaces).toEqual(['ws_a', 'ws_b']);

  await second.setExpandedWorkspaces([]);
  await second.flush();

  const third = new DesktopUiStateStore(root);
  expect((await third.read()).expandedWorkspaces).toEqual([]);
});

test('persists turn disclosures, prunes graduated turns, and enforces per-session bounds', async () => {
  const root = await makeTempRoot();
  const store = new DesktopUiStateStore(root);
  await store.setTurnDisclosure('ses_1', 'trn_1', {
    processShown: true,
    sections: { 'sec-1': true },
    userFolds: { ev_1: 'expanded' },
  });
  await store.setTurnDisclosure('ses_1', 'trn_2', { processShown: false });
  await store.setTurnDisclosure('ses_1', 'trn_3', { userFolds: { ev_3: 'expanded' } });
  await store.flush();

  const reloaded = new DesktopUiStateStore(root);
  expect((await reloaded.read()).recentTurnDisclosures.ses_1).toEqual({
    trn_1: {
      processShown: true,
      sections: { 'sec-1': true },
      userFolds: { ev_1: 'expanded' },
    },
    trn_2: { processShown: false },
    trn_3: { userFolds: { ev_3: 'expanded' } },
  });

  await reloaded.pruneSessionTurns('ses_1', ['trn_2', 'trn_3']);
  await reloaded.flush();
  expect(Object.keys((await reloaded.read()).recentTurnDisclosures.ses_1 ?? {})).toEqual([
    'trn_2',
    'trn_3',
  ]);

  // Setting an empty disclosure deletes that entry cleanly.
  await reloaded.setTurnDisclosure('ses_1', 'trn_2', {});
  await reloaded.flush();
  expect(Object.keys((await reloaded.read()).recentTurnDisclosures.ses_1 ?? {})).toEqual(['trn_3']);

  // Enforces MAX_PERSISTED_TURNS_PER_SESSION by dropping oldest turns.
  for (let i = 0; i < MAX_PERSISTED_TURNS_PER_SESSION + 3; i += 1) {
    await reloaded.setTurnDisclosure('ses_bound', `trn_${i}`, { processShown: true });
  }
  const boundTurns = Object.keys((await reloaded.read()).recentTurnDisclosures.ses_bound ?? {});
  expect(boundTurns).toHaveLength(MAX_PERSISTED_TURNS_PER_SESSION);
  expect(boundTurns).not.toContain('trn_0');
  expect(boundTurns).toContain(`trn_${MAX_PERSISTED_TURNS_PER_SESSION + 2}`);
});

test('recovers safely from corrupted JSON and rejects unsafe keys', async () => {
  const root = await makeTempRoot();
  const dir = join(root, 'desktop');
  const store = new DesktopUiStateStore(root);
  await store.setExpandedWorkspaces(['ws_1']);
  await store.flush();

  await writeFile(join(dir, 'ui-state.v1.json'), '{broken json', 'utf8');
  const recovered = new DesktopUiStateStore(root);
  expect(await recovered.read()).toEqual({ expandedWorkspaces: null, recentTurnDisclosures: {} });

  const sanitized = readDesktopUiState({
    expandedWorkspaces: ['ws_ok', '__proto__', 123, 'ws_ok'],
    recentTurnDisclosures: {
      __proto__: { trn_1: { processShown: true } },
      ses_1: {
        constructor: { processShown: true },
        trn_1: {
          processShown: true,
          sections: { ok: true, prototype: false },
          userFolds: { ev_1: 'expanded', bad: 'other' },
        },
      },
    },
  });
  expect(sanitized).toEqual({
    expandedWorkspaces: ['ws_ok'],
    recentTurnDisclosures: {
      ses_1: {
        trn_1: {
          processShown: true,
          sections: { ok: true },
          userFolds: { ev_1: 'expanded' },
        },
      },
    },
  });

  expect(isDesktopUiStateCommand({ kind: 'get' })).toBe(true);
  expect(
    isDesktopUiStateCommand({ kind: 'set-expanded-workspaces', workspaceIds: ['__proto__'] }),
  ).toBe(false);
  expect(
    isDesktopUiStateCommand({
      kind: 'set-turn-disclosure',
      sessionId: 'ses_1',
      turnTaskId: 'trn_1',
      disclosure: { extra: true },
    }),
  ).toBe(false);

  const file = await readFile(join(dir, 'ui-state.v1.json'), 'utf8');
  expect(file).toBe('{broken json');
});
