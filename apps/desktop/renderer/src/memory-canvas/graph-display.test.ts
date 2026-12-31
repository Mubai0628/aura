import { afterEach, expect, test, vi } from 'vitest';
import { emptyGraph, nodeKey, type GraphState } from './graph-store';
import { GraphDisplay } from './graph-display';
import { at, pair } from './memory-page.test-support';

afterEach(() => {
  vi.useRealTimers();
});

const session = { subscription_id: 'art_session', scope_epoch: '1' };

function revision(value: number): GraphState {
  return {
    ...emptyGraph(session),
    revision: String(value),
    layoutRevision: String(value),
    nodes: new Map(pair.nodes.map((node) => [nodeKey(node.id), node])),
    positions: new Map(pair.nodes.map((node, i) => [nodeKey(node.id), at(value + i, i)])),
    links: new Map([['edge', pair.links[0]!]]),
    version: value,
  };
}

test('input defers repeated layouts, drops stale work and releases the latest revision', () => {
  const shown: GraphState[] = [];
  const display = new GraphDisplay((state) => shown.push(state), vi.fn());
  display.accept(revision(1));
  display.input('press');
  display.accept(revision(2));
  display.accept(revision(3));
  expect(shown.map((s) => s.revision)).toEqual(['1']);
  display.input('release');
  expect(shown.map((s) => s.revision)).toEqual(['1', '3']);
  display.input('press');
  display.accept(revision(4));
  display.resync(true);
  display.input('release');
  expect(shown.at(-1)?.revision).toBe('3');
});

test('wheel deferral never leaves a forgotten memory in the visible scene or hit index', () => {
  vi.useFakeTimers();
  const shown: GraphState[] = [];
  const display = new GraphDisplay((state) => shown.push(state), vi.fn());
  display.accept(revision(1));
  display.input('wheel');
  display.accept(revision(2));
  display.forget(pair.nodes[0]!);
  const hidden = nodeKey(pair.nodes[0]!.id);
  expect(shown.at(-1)?.nodes.has(hidden)).toBe(false);
  expect(shown.at(-1)?.positions.has(hidden)).toBe(false);
  expect(shown.at(-1)?.links.size).toBe(0);
  display.accept(revision(3));
  vi.advanceTimersByTime(180);
  expect(shown.at(-1)?.nodes.has(hidden)).toBe(false);
  expect(shown.at(-1)?.nodes.size).toBe(1);
  expect(display.busy).toBe(false);
});

test('withdraws an endpoint before a long replacement finishes during a gesture', () => {
  const shown: GraphState[] = [];
  const display = new GraphDisplay((state) => shown.push(state), vi.fn());
  display.accept(revision(1));
  display.input('press');
  display.accept(revision(2));
  display.withdraw([pair.nodes[1]!.id]);
  expect(shown.at(-1)?.nodes.size).toBe(1);
  display.input('release');
  expect(shown.at(-1)?.nodes.size).toBe(1);
  expect(shown.at(-1)?.revision).toBe('2');
});

test('an explicitly restored identical revision can return before the first removal delta', () => {
  const shown: GraphState[] = [];
  const display = new GraphDisplay((state) => shown.push(state), vi.fn());
  display.accept(revision(1));
  display.forget(pair.nodes[0]!);
  display.accept(revision(2));
  expect(shown.at(-1)?.nodes.size).toBe(1);
  display.restored(pair.nodes[0]!.id);
  display.accept(revision(3));
  expect(shown.at(-1)?.nodes.size).toBe(2);
});
