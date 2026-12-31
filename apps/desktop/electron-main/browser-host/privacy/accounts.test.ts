// @vitest-environment node
import { afterEach, beforeEach, expect, it } from 'vitest';
import { link, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { AccountBook } from './accounts.js';
import { parsePrivacy } from './command.js';
import { siteDomain, sharingOrigins } from './origins.js';

const origin = 'https://login.shop.example.co.uk:8041';
const username = 'fixture-user@example.test';
const password = 'synthetic value';
let root: string;
let writable = true;
const seal = {
  isEncryptionAvailable: () => true,
  encryptStringAsync: async (value: string) => {
    if (!writable) throw Error('unavailable');
    return Buffer.from(value, 'utf8').reverse();
  },
  decryptStringAsync: async (data: Buffer) => ({
    result: Buffer.from(data).reverse().toString('utf8'),
  }),
};
beforeEach(async () => {
  writable = true;
  root = await mkdtemp(join(tmpdir(), 'aura-accounts-'));
});
afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});
const vault = () => new AccountBook(root, seal);
it('keeps the two saved accounts separate from site data, port, and other hostnames', async () => {
  const current = vault();
  await Promise.all([
    current.save({ origin, username, password }),
    current.save({ origin, username: 'other', password: 'second' }),
  ]);
  const listed = await vault().list();
  expect(listed.accounts).toHaveLength(2);
  expect(JSON.stringify(listed)).not.toContain(username);
  expect(JSON.stringify(listed)).not.toContain(password);
  for (const entry of listed.accounts) {
    await expect(vault().get('https://login.shop.example.co.uk', entry.id)).rejects.toThrow();
    await expect(vault().get('https://shop.example.co.uk:8041', entry.id)).rejects.toThrow();
  }
  const [file] = await readdir(root);
  expect((await readFile(join(root, file!))).includes(username)).toBe(false);
  const id = listed.accounts[0]!.id;
  const first = await current.get(origin, id);
  writable = false;
  await expect(current.save({ ...first, password: 'updated' })).rejects.toThrow();
  expect(await vault().get(origin, id)).toEqual(first);
  writable = true;
  await current.save({ ...first, password: 'updated' });
  expect((await vault().get(origin, id)).password).toBe('updated');
  await current.delete(id);
  await expect(vault().get(origin, id)).rejects.toThrow();
  expect((await vault().list()).accounts).toHaveLength(1);
});
it('does not treat a protection-service error as a missing account file', async () => {
  await vault().save({ origin, username, password });
  const [entry] = (await vault().list()).accounts;
  const offline = new AccountBook(root, {
    ...seal,
    decryptStringAsync: async () => {
      throw Object.assign(new Error('fixture unsealing failed'), { code: 'ENOENT' });
    },
  });
  await expect(
    offline.save({ origin, username: 'additional', password: 'second' }),
  ).rejects.toThrow();
  expect(await vault().get(origin, entry!.id)).toEqual({ origin, username, password });
});

it('does not read or replace a linked private record', async () => {
  await vault().save({ origin, username, password });
  const [file] = await readdir(root);
  const record = join(root, file!);
  const alias = join(root, 'synthetic-alias');
  await link(record, alias);
  const before = await readFile(record);
  await expect(vault().list()).rejects.toThrow();
  await expect(vault().block(origin, true)).rejects.toThrow();
  expect(await readFile(record)).toEqual(before);
});

it('does not silently recreate an unavailable account book or fall back to plaintext', async () => {
  await expect(
    vault().save({ origin: 'http://unsafe.test', username, password }),
  ).rejects.toThrow();
  await vault().block(origin, true);
  expect((await vault().list()).blocked).toEqual([origin]);
  await expect(vault().save({ origin, username, password })).rejects.toThrow();
  await vault().block(origin, false);
  await vault().save({ origin, username, password });
  const [file] = await readdir(root);
  await writeFile(join(root, file!), Buffer.from('invalid'));
  await expect(vault().list()).rejects.toThrow();
  await expect(vault().save({ origin, username, password })).rejects.toThrow();
  expect(await readFile(join(root, file!), 'utf8')).toBe('invalid');
  await expect(
    new AccountBook(root, { ...seal, isEncryptionAvailable: () => false }).list(),
  ).rejects.toThrow();
});
it('previews the cookie boundary, including private registries and sibling origins', () => {
  expect(siteDomain(origin)).toBe('example.co.uk');
  expect(siteDomain('https://my-blog.github.io')).toBe('my-blog.github.io');
  expect(siteDomain('https://127.0.0.1:8443')).toBe('127.0.0.1');
  expect(
    sharingOrigins(origin, [
      origin,
      'https://id.example.co.uk',
      'https://notexample.co.uk',
      'https://shop.test',
    ]),
  ).toEqual(['https://id.example.co.uk', origin]);
});
it('accepts only a host-issued token for filling, never passwords, arbitrary scripts or unpreviewed clearing', () => {
  const cmd = {
    kind: 'fill',
    sessionId: 'one',
    pageId: 'two',
    id: '71d45b04-96bf-4e8a-bdad-846e21ec2f4e',
    authorization: '123e4567-e89b-42d3-a456-426614174000',
  };
  expect(parsePrivacy(cmd)).toEqual(cmd);
  for (const bad of [
    { ...cmd, password },
    { ...cmd, authorization: 'bad' },
    { kind: 'clear', origin },
    { ...cmd, script: 'x' },
    { kind: 'preview', origin: 'https://a.test/login?token=1' },
  ])
    expect(parsePrivacy(bad)).toBeUndefined();
});
