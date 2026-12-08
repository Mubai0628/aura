// @vitest-environment node
import { expect, test } from 'vitest';
import { readFile } from 'node:fs/promises';
import { isAgentParams, parseAgentResult } from '../shared/agent-validation.js';

test('generated UI settings validators accept omitted or boolean canvas preferences', () => {
  const command = 'ui.settings.update';
  const old = { show_debug_information: false, default_terminal: 'power_shell' };
  const update = (settings: unknown) => ({ expected_revision: 1, settings });
  const snapshot = (settings: unknown) => ({ revision: 2, settings, issue: null });
  for (const settings of [old, { ...old, high_frame_rate: false, memory_entrance: false }]) {
    expect(isAgentParams(command, update(settings))).toBe(true);
    expect(parseAgentResult('ui.settings.get', snapshot(settings))).toEqual(snapshot(settings));
    expect(parseAgentResult(command, snapshot(settings))).toEqual(snapshot(settings));
  }
  for (const field of ['high_frame_rate', 'memory_entrance']) {
    for (const value of ['false', 0, null, {}]) {
      const settings = { ...old, [field]: value };
      expect(isAgentParams(command, update(settings))).toBe(false);
      expect(() => parseAgentResult(command, snapshot(settings))).toThrow('Invalid Agent result');
    }
  }
});

test('the Rust-generated fixtures round-trip through the Main request and reply validators', async () => {
  const raw = await readFile(
    new URL('../../../fixtures/contracts/ui-settings.v1.json', import.meta.url),
    'utf8',
  );
  const fixture: { get: unknown; update: unknown; updated: unknown } = JSON.parse(raw);
  const get = parseAgentResult('ui.settings.get', fixture.get);
  expect(get.settings).not.toHaveProperty('high_frame_rate');
  expect(get.settings).not.toHaveProperty('memory_entrance');
  expect(isAgentParams('ui.settings.update', fixture.update)).toBe(true);
  const saved = parseAgentResult('ui.settings.update', fixture.updated);
  expect(saved.settings).toMatchObject({ high_frame_rate: false, memory_entrance: false });
});
