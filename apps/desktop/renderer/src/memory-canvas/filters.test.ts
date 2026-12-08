import { describe, expect, it } from 'vitest';
import type { GraphFacet } from '@aura/contracts/generated';
import { FACET_LABEL } from './canvas-words';
import { DEFAULT_FILTERS, toFilter, type Filters } from './filters';

const facets = (lines: Filters['lines']) =>
  toFilter({ ...DEFAULT_FILTERS, lines }, undefined).facets;

describe('line filter', () => {
  it('asks for every line when all are shown', () => {
    expect(facets('all')).toBeUndefined();
  });

  it('keeps only the computed association for automatic lines', () => {
    expect(facets('automatic')).toEqual(['association']);
  });

  it('puts changed statements with the explicit lines', () => {
    expect(facets('explicit')).toContain('changed_statement');
    expect(facets('explicit')).not.toContain('association');
  });

  it('splits every facet into exactly one of the two settings', () => {
    const all = Object.keys(FACET_LABEL) as GraphFacet[];
    const split = [...facets('automatic')!, ...facets('explicit')!];
    expect([...split].sort()).toEqual([...all].sort());
  });
});
