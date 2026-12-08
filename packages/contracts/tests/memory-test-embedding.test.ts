import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import type { AnySchema } from 'ajv';
import { expect, test } from 'vitest';
import { createContractValidator } from '../src/validation.js';

test('calibration capture validates its own DTO without publishing a desktop route', async () => {
  const root = resolve(import.meta.dirname, '../../..');
  const schema = JSON.parse(
    await readFile(resolve(root, 'resources/schemas/aura-contracts.schema.json'), 'utf8'),
  ) as { $defs: Record<string, AnySchema> };
  const validate = (name: string) =>
    createContractValidator({ $defs: schema.$defs, $ref: `#/$defs/${name}` });
  const request = validate('MemoryTestEmbedRequest');
  expect(request({ kind: 'note', texts: ['Synthetic body'], expected_revision: 2 })).toBe(true);
  expect(request({ kind: 'query', texts: [], expected_revision: 2 })).toBe(false);
  expect(request({ kind: 'context', texts: ['Synthetic body'], expected_revision: 2 })).toBe(false);
  expect(
    request({
      kind: 'note',
      texts: ['Synthetic body'],
      expected_revision: 2,
      endpoint: 'external',
    }),
  ).toBe(false);

  const hash = { algorithm: 'sha256', hex: 'f'.repeat(64) };
  const identity = {
    catalog_provider_id: 'fixture',
    catalog_model_id: 'fixture-embed',
    model: 'fixture-embed',
    endpoint_fingerprint: hash,
    space_id: hash,
    dimensions: 2,
    max_input_bytes: 512,
  };
  const result = validate('MemoryTestEmbedResponse');
  expect(result({ identity, vectors: [[1, 0]] })).toBe(true);
  for (const max_input_bytes of [8192, 16384]) {
    expect(result({ identity: { ...identity, max_input_bytes }, vectors: [[1, 0]] })).toBe(true);
  }
  expect(result({ identity: { ...identity, max_input_bytes: 16385 }, vectors: [[1, 0]] })).toBe(
    false,
  );
  expect(result({ identity, vectors: [['fake']] })).toBe(false);
  const inventory = await readFile(resolve(root, 'resources/ipc/routes.v1.json'), 'utf8');
  expect(inventory).not.toContain('memory.test.embed');
});
