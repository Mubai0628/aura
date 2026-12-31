import { expect, it } from 'vitest';
import { isAgentParams, parseAgentResult } from './agent-validation.js';

const id = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const at = '2026-09-09T00:00:00Z';
const point = { session_id: `ses_${id}`, turn_task_id: `trn_${id}` };

it('accepts the Core review proof only on continue, never a boolean override or a script', () => {
  const revision = { algorithm: 'blake3', hex: 'a'.repeat(64) };
  const resume = { ...point, expected_revision: '3', root_user_event_id: `evt_${id}` };
  expect(isAgentParams('agent.continue', resume)).toBe(true);
  expect(isAgentParams('agent.continue', { ...resume, reviewed_interruption: revision })).toBe(
    true,
  );
  for (const invalid of [true, 'skip', { script: 'echo' }, { ...revision, force: true }]) {
    expect(isAgentParams('agent.continue', { ...resume, reviewed_interruption: invalid })).toBe(
      false,
    );
  }
  expect(
    isAgentParams('agent.changes.preview', { ...point, reviewed_interruption: revision }),
  ).toBe(false);
  const command = {
    tool_call_id: `tcl_${id}`,
    shell: 'powershell',
    script: 'echo',
    process_id: 123,
    process_state: 'ended',
  };
  const view = (state: string) => ({
    revision: 'files',
    gaps: [],
    entries: [],
    review: {
      confirmed_through: point.turn_task_id,
      later_turns: 0,
      later_inputs: [],
      attempts: [],
      interruption: { revision, commands: [{ ...command, process_state: state }] },
    },
  });
  expect(parseAgentResult('agent.changes.preview', view('ended'))).toEqual(view('ended'));
  expect(() => parseAgentResult('agent.changes.preview', view('guess'))).toThrow();
});

it('binds edit ranges to user events and only permits an explicit reapplication flag', () => {
  const range = { ...point, since_user_event_id: `evt_${id}` };
  const write = { ...point, revision: 'checked', paths: ['index.html'] };
  expect(isAgentParams('agent.changes.preview', range)).toBe(true);
  expect(
    isAgentParams('agent.changes.preview', { ...range, since_user_event_id: point.turn_task_id }),
  ).toBe(false);
  expect(
    isAgentParams('agent.changes.restore', {
      ...write,
      ...range,
      confirmed_through: point.turn_task_id,
    }),
  ).toBe(true);
  expect(isAgentParams('agent.changes.restore', { ...write, reapply: true })).toBe(true);
  expect(isAgentParams('agent.changes.restore', { ...write, reapply: 'true' })).toBe(false);
  expect(
    isAgentParams('agent.changes.restore', {
      ...write,
      paths: Array.from({ length: 70 }, (_, i) => i + '.md'),
    }),
  ).toBe(true);
  expect(isAgentParams('agent.changes.preview', { ...point, paths: ['index.html'] })).toBe(false);
  const receipt = {
    revision: 'reverted',
    gaps: [],
    entries: [
      {
        path: 'test.md',
        kind: 'restored',
        can_restore: false,
        can_reapply: true,
        diff: '+answer',
        had_changes: false,
        keeps_edits: false,
      },
    ],
  };
  expect(parseAgentResult('agent.changes.restore', receipt)).toEqual(receipt);
});

it('distinguishes an exact edit boundary from an ordinary branch on both sides of the bridge', () => {
  const route = 'agent.session.branch';
  const before_user_event_id = `evt_${id}`;
  const origin = {
    source_session_id: point.session_id,
    source_title: 'Original',
    source_turn_task_id: point.turn_task_id,
    turn_number: 1,
    created_at: at,
  };
  const made = {
    session_id: 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAW',
    workspace_id: `wsp_${id}`,
    title: 'Branch',
    origin,
  };
  expect(isAgentParams(route, point)).toBe(true);
  expect(isAgentParams(route, { ...point, before_user_event_id })).toBe(true);
  expect(isAgentParams(route, { ...point, before_user_event_id: point.turn_task_id })).toBe(false);
  expect(parseAgentResult(route, made)).toEqual(made);
  const edited = { ...made, origin: { ...origin, before_user_event_id } };
  expect(parseAgentResult(route, edited)).toEqual(edited);
  expect(() =>
    parseAgentResult(route, { ...made, origin: { ...origin, before_user_event_id: 7 } }),
  ).toThrow();
});

it('separates changing text from recovering a submission and restoring selected files', () => {
  expect(isAgentParams('agent.changes.preview', point)).toBe(true);
  expect(isAgentParams('agent.changes.restore', point)).toBe(false);
  expect(
    isAgentParams('agent.changes.restore', { ...point, revision: 'snapshot', paths: [] }),
  ).toBe(false);
  expect(isAgentParams('agent.session.branch', { ...point, paths: ['note.md'] })).toBe(false);
  const held = { session_id: point.session_id, action: 'inspect' };
  expect(isAgentParams('agent.submission.resolve', held)).toBe(true);
  expect(isAgentParams('agent.submission.resolve', { ...held, text: 'replacement' })).toBe(false);
});
