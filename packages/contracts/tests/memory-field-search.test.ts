import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import type { AnySchema } from 'ajv';
import { expect, test } from 'vitest';
import { createContractValidator } from '../src/validation.js';
import type { MemorySearchInput } from '../src/generated/contracts.js';

const root = resolve(import.meta.dirname, '../../..');
const schema = JSON.parse(
  await readFile(resolve(root, 'resources/schemas/aura-contracts.schema.json'), 'utf8'),
) as { $defs: Record<string, AnySchema> };
const validator = (name: string) =>
  createContractValidator({ $defs: schema.$defs, $ref: '#/$defs/' + name });

test('every posted memory query must choose a nonempty field set', () => {
  const validate = validator('MemorySearchInput');
  const request: MemorySearchInput = {
    scope: 'project',
    queries: [
      {
        fields: ['body', 'title'],
        query: '页眉',
        subject: { fields: ['tag', 'title'], query: '青杉' },
      },
      { fields: ['created_at'], query: '2024-02-29', limit: 3, status: 'archived' },
    ],
  };
  expect(validate(request)).toBe(true);
  for (const query of [
    { query: 'no fields' },
    { fields: ['body'], query: '页眉', subject: { query: '青杉' } },
    { fields: ['tag'], query: 'gold', subject: { fields: [], query: 'report' } },
    { fields: ['title'], query: 'gold', subject: { fields: ['all'], query: 'report' } },
    { fields: ['body'], query: 'gold', include_inactive: true },
    { fields: ['tag'], query: 'gold', status: 'any' },
    { fields: [], query: 'empty' },
    { fields: ['any'], query: 'broad' },
    { fields: ['body'], query: '' },
    { fields: ['tag'], query: 'gold', limit: 101 },
  ]) {
    expect(validate({ ...request, queries: [request.queries[0], query] })).toBe(false);
  }
  expect(validate({ scope: 'global', query: 'ambiguous' })).toBe(false);
  expect(validate({ scope: 'global', queries: [] })).toBe(false);
});

test('a number has a revision, source and typed evidence and an empty result is distinguishable', () => {
  const validate = validator('MemorySearchToolResult');
  const hit = {
    reference: 'n1',
    hash: 'a'.repeat(64),
    path: 'rules/note.md',
    title: 'Current',
    metadata: { id: 'mem_00000000000000000000000013', status: 'active' },
    matches: [{ field: 'filename', evidence: 'note.md' }],
  };
  const data = (row: unknown) => ({
    scope: 'project',
    results: [
      { hits: [row], more: true, incomplete: false },
      { hits: [], more: false, incomplete: false },
    ],
  });
  expect(validate(data(hit))).toBe(true);
  expect(
    validate(data({ ...hit, subject_matches: [{ field: 'title', evidence: 'Current' }] })),
  ).toBe(true);
  expect(validate(data({ ...hit, subject_matches: [{ field: 'body' }] }))).toBe(false);
  expect(validate(data({ ...hit, matches: [{ field: 'all', evidence: 'unknown' }] }))).toBe(false);
  expect(validate(data({ ...hit, matches: [{ field: 'tag' }] }))).toBe(false);
  expect(validate(data({ ...hit, hash: undefined }))).toBe(false);
  expect(validate({ hits: [hit], incomplete: false })).toBe(false);
});
