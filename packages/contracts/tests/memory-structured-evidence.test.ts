import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import type { AnySchema } from 'ajv';
import { expect, test } from 'vitest';
import { createContractValidator } from '../src/validation.js';

const root = resolve(import.meta.dirname, '../../..');
const schema = JSON.parse(
  await readFile(resolve(root, 'resources/schemas/aura-contracts.schema.json'), 'utf8'),
) as { $defs: Record<string, AnySchema> };
const validate = (name: string) =>
  createContractValidator({ $defs: schema.$defs, $ref: `#/$defs/${name}` });

test('legacy memory inputs retain structural data while retired maintenance contracts stay unpublished', () => {
  const structured_evidence = {
    subjects: [{ label: 'Fern', role: 'mentioned' }, 12],
    engineering_mentions: [{ path_or_symbol: 'src/fern.rs' }],
  };
  const item = { path: 'rules/fern.md', category: 'rules', body: '# Fern' };
  const create = validate('MemoryCreateInput');
  expect(create({ scope: 'project', items: [item] })).toBe(true);
  expect(create({ scope: 'project', items: [{ ...item, structured_evidence }] })).toBe(true);
  expect(create({ scope: 'project', items: [{ ...item, artifact_id: 'untrusted' }] })).toBe(false);

  const update = validate('MemoryUpdateInput');
  expect(
    update({
      scope: 'project',
      items: [
        {
          target: { kind: 'path', path: item.path },
          expected_hash: 'a'.repeat(64),
          structured_evidence,
        },
      ],
    }),
  ).toBe(true);

  expect(schema.$defs).not.toHaveProperty('MemoryMaintenanceOutput');
  expect(schema.$defs).not.toHaveProperty('MemoryMaintenanceRun');
});

test('structure views distinguish stale and unresolved evidence from a valid source revision', () => {
  const view = validate('StructuredEvidenceView');
  expect(view({ state: 'stale' })).toBe(true);
  expect(view({ state: 'unbound' })).toBe(true);
  expect(view({ state: 'made-up' })).toBe(false);
  expect(view({ state: 'bound', declaration: { artifact_id: 'made-up' } })).toBe(false);

  const mutation = validate('MemoryStructuredMutationResult');
  expect(mutation({ entries: [] })).toBe(true);
  expect(
    mutation({
      entries: [],
      structured_evidence_issues: [
        { memory_id: 'made-up', field: 'subjects[0]', reason: 'made-up' },
      ],
    }),
  ).toBe(false);
});
