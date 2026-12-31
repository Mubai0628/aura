import { mkdtemp, readFile, readdir, realpath, rm, writeFile, rename } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { SubmissionJournal } from './submission-journal.js';
import { createAuraId } from './ids.js';
import type { AgentMainParams } from '../shared/generated/routes.js';

let root: string;
const session = createAuraId('civ').replace('civ_', 'ses_');
const message = {
  session_id: session,
  text: 'private draft',
  destination: { lane: 'next_turn' },
  attachments: [{ kind: 'text', name: 'n.txt', text: 'notes' }],
} as AgentMainParams['agent.submit'];
const seal = {
  isEncryptionAvailable: () => true,
  encryptStringAsync: (s: string) => Promise.resolve(Buffer.from(s).reverse()),
  decryptStringAsync: (bytes: Buffer) =>
    Promise.resolve({ result: Buffer.from(bytes).reverse().toString() }),
};
beforeEach(async () => {
  root = await realpath(await mkdtemp(join(tmpdir(), 'aura-submit-')));
});

test('installer waits for active encryption and cannot discard an uncertain submission', async () => {
  const encrypting = Promise.withResolvers<void>();
  const allow = Promise.withResolvers<void>();
  const journal = new SubmissionJournal(root, {
    ...seal,
    async encryptStringAsync(text) {
      encrypting.resolve();
      await allow.promise;
      return seal.encryptStringAsync(text);
    },
  });
  const send = vi.fn().mockRejectedValue(new Error('offline'));
  const pending = journal.submit('agent.submit', message, send);
  await encrypting.promise;
  expect(journal.pauseForInstaller('first')).toBe(false);
  allow.resolve();
  await expect(pending).rejects.toThrow('offline');
  expect(journal.pauseForInstaller('first')).toBe(true);
  journal.resumeAfterInstaller('other');
  await expect(journal.forget(session)).rejects.toThrow('busy');
  await expect(journal.submit('agent.submit', message, send)).rejects.toThrow('busy');
  journal.resumeAfterInstaller('first');
  const inspect = vi.fn().mockResolvedValue(false);
  const result = await journal.resolve({ session_id: session, action: 'inspect' }, inspect, send);
  expect(result.state).toBe('unaccepted');
  expect(inspect).toHaveBeenCalledWith(session, send.mock.calls[0]![2]);
  expect(send).toHaveBeenCalledOnce();
});
afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});
test('an empty opening inspection permits one immediate send, even after a double click', async () => {
  const journal = new SubmissionJournal(root, seal);
  const send = vi.fn().mockResolvedValue('sent');
  const inspect = vi.fn();
  const check = journal.resolve({ session_id: session, action: 'inspect' }, inspect, send);
  const first = journal.submit('agent.submit', message, send);
  const second = journal.submit('agent.submit', message, send);
  const results = await Promise.allSettled([first, second]);
  expect(await check).toEqual({ state: 'none' });
  expect(results[0]).toEqual({ status: 'fulfilled', value: 'sent' });
  expect(results[1]).toMatchObject({
    status: 'rejected',
    reason: new Error('agent.submission_busy'),
  });
  expect(inspect).not.toHaveBeenCalled();
  expect(send).toHaveBeenCalledOnce();
  expect(await readdir(root)).toEqual([]);
});

test('a send racing a real receipt check cannot replay the original or discard its record', async () => {
  const journal = new SubmissionJournal(root, seal);
  const send = vi.fn().mockRejectedValue(new Error('lost'));
  await expect(journal.submit('agent.submit', message, send)).rejects.toThrow('lost');
  const receipt = Promise.withResolvers<boolean>();
  const inspect = vi.fn().mockReturnValue(receipt.promise);
  const request = { session_id: session, action: 'inspect' as const };
  const first = journal.resolve(request, inspect, send);
  const other = journal.resolve(request, inspect, send);
  const raced = journal.submit('agent.submit', message, send);
  const result = Promise.allSettled([first, other, raced]);
  expect(journal.pauseForInstaller('during-check')).toBe(false);
  receipt.resolve(false);
  const [a, b, submission] = await result;
  expect(a).toMatchObject({ status: 'fulfilled', value: { state: 'unaccepted' } });
  expect(a).toEqual(b);
  expect(submission).toMatchObject({
    status: 'rejected',
    reason: new Error('agent.submission_busy'),
  });
  expect(inspect).toHaveBeenCalledOnce();
  expect(send).toHaveBeenCalledOnce();
  expect(await readdir(root)).toHaveLength(1);
});

test('a lost response after admission is reconciled on restart without another send', async () => {
  const before = new SubmissionJournal(root, seal);
  const send = vi.fn().mockRejectedValue(new Error('lost'));
  await expect(before.submit('agent.submit', message, send)).rejects.toThrow('lost');
  const [file] = await readdir(root);
  expect((await readFile(join(root, file!))).includes('private draft')).toBe(false);
  const after = new SubmissionJournal(root, seal);
  const inspect = vi.fn().mockResolvedValue(true);
  expect(
    (await after.resolve({ session_id: session, action: 'inspect' }, inspect, send)).state,
  ).toBe('accepted');
  expect(inspect).toHaveBeenCalledWith(session, send.mock.calls[0]![2]);
  expect(send).toHaveBeenCalledTimes(1);
  expect(await readdir(root)).toEqual([]);
});
test('an explicit retry uses exactly the old submission and command id and is single-flight', async () => {
  const journal = new SubmissionJournal(root, seal);
  const send = vi.fn().mockRejectedValueOnce(new Error('died')).mockResolvedValue({});
  await expect(journal.submit('agent.submit', message, send)).rejects.toThrow();
  const inspect = vi.fn().mockResolvedValue(false);
  const pending = await journal.resolve({ session_id: session, action: 'inspect' }, inspect, send);
  expect(pending.state).toBe('unaccepted');
  expect(send).toHaveBeenCalledTimes(1);
  const req = { session_id: session, action: 'retry' as const, token: pending.token! };
  const result = await Promise.allSettled([
    journal.resolve(req, inspect, send),
    journal.resolve(req, inspect, send),
  ]);
  expect(result.some((r) => r.status === 'fulfilled' && r.value.state === 'accepted')).toBe(true);
  expect(send).toHaveBeenCalledTimes(2);
  expect(send.mock.calls[1]).toEqual(send.mock.calls[0]);
  // A second window can present the first window's stale action after cleanup.
  await expect(journal.resolve(req, inspect, send)).rejects.toThrow('stale');
  await expect(journal.resolve({ ...req, action: 'discard' }, inspect, send)).rejects.toThrow(
    'stale',
  );
  expect(send).toHaveBeenCalledTimes(2);
});
test('failed encryption, missing proof and mutable file references never authorize another send', async () => {
  const bad = new SubmissionJournal(root, { ...seal, isEncryptionAvailable: () => false });
  const send = vi.fn().mockRejectedValue(new Error('lost'));
  await expect(bad.submit('agent.submit', message, send)).rejects.toThrow();
  expect(send).not.toHaveBeenCalled();
  const journal = new SubmissionJournal(root, seal);
  const file = { ...message, attachments: [{ kind: 'file' as const, path: 'C:/example.txt' }] };
  await expect(journal.submit('agent.submit', file, send)).rejects.toThrow('lost');
  const inspect = vi.fn().mockRejectedValueOnce(new Error('offline')).mockResolvedValue(false);
  await expect(
    journal.resolve({ session_id: session, action: 'inspect' }, inspect, send),
  ).rejects.toThrow('offline');
  const pending = await journal.resolve({ session_id: session, action: 'inspect' }, inspect, send);
  expect(pending.state).toBe('reselect');
  await expect(
    journal.resolve({ session_id: session, action: 'retry', token: pending.token! }, inspect, send),
  ).rejects.toThrow();
  expect(send).toHaveBeenCalledTimes(1);
});
test('a picked local file reference is bound to its exact bytes for an explicit cold retry', async () => {
  const path = join(root, 'input.pdf');
  await writeFile(path, Buffer.from([97, 98, 99]));
  const directory = join(root, 'pending');
  const first = new SubmissionJournal(directory, seal, (value) => value === path);
  const send = vi.fn().mockRejectedValueOnce(new Error('lost')).mockResolvedValueOnce({});
  const value = { ...message, attachments: [{ kind: 'file' as const, path }] };
  await expect(first.submit('agent.submit', value, send)).rejects.toThrow('lost');
  const previous = send.mock.calls[0]!;
  expect(previous[1].attachments[0].expected_hash).toEqual({
    algorithm: 'sha256',
    hex: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  });
  const cold = new SubmissionJournal(directory, seal);
  const receipt = vi.fn().mockResolvedValue(false);
  const view = await cold.resolve({ session_id: session, action: 'inspect' }, receipt, send);
  expect(view.state).toBe('unaccepted');
  expect(send).toHaveBeenCalledTimes(1);
  await cold.resolve({ session_id: session, action: 'retry', token: view.token! }, receipt, send);
  expect(send.mock.calls[1]).toEqual(previous);
});

test.each(['edited', 'replaced', 'missing'])(
  'a picked reference that is %s cannot be silently resubmitted',
  async (cause) => {
    const path = join(root, 'source.zip');
    await writeFile(path, 'same');
    const journal = new SubmissionJournal(join(root, 'pending'), seal, (value) => value === path);
    const send = vi.fn().mockRejectedValue(new Error('lost'));
    const value = { ...message, attachments: [{ kind: 'file' as const, path }] };
    await expect(journal.submit('agent.submit', value, send)).rejects.toThrow('lost');
    const no = async () => false;
    const initial = await journal.resolve({ session_id: session, action: 'inspect' }, no, send);
    expect(initial.state).toBe('unaccepted');
    if (cause === 'edited') await writeFile(path, 'edit');
    else {
      await rename(path, join(root, 'previous.zip'));
      if (cause === 'replaced') await writeFile(path, 'same');
    }
    await expect(
      journal.resolve({ session_id: session, action: 'retry', token: initial.token! }, no, send),
    ).rejects.toThrow('reselect');
    expect(
      (await journal.resolve({ session_id: session, action: 'inspect' }, no, send)).state,
    ).toBe('reselect');
    expect(send).toHaveBeenCalledTimes(1);
  },
);
