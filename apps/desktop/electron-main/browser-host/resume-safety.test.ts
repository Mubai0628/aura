// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { execute } from './actions.js';
import { command, S, setup, type Contents } from './executor-fakes.js';

const page = 'model';
const input = () =>
  command(
    { kind: 'click', x: 12, y: 40, button: 'left', double: false, element: null },
    '127.0.0.1',
  );
const opened = () => {
  const fixture = setup();
  fixture.pages.open(S, page);
  const contents = fixture.pages.contents(S, page) as Contents;
  contents.url = 'http://127.0.0.1:9/records';
  return fixture;
};

describe('the model must re-observe a page before resuming input', () => {
  it('will not use a snapshot from another visit to the same host', async () => {
    const { deps, tools } = opened();
    const result = await execute(deps, {
      ...input(),
      expected_document_id: 'old-page',
    } as ReturnType<typeof input>);
    expect(result.outcome.outcome).toBe('refused');
    expect(tools.methods().filter((m) => m.startsWith('Input.'))).toEqual([]);
  });
  it('blocks a user takeover during the last asynchronous setup step', async () => {
    const { pages, deps, tools } = opened();
    deps.emulate = async () => {
      pages.setUserControl(S, page, true);
      return 1;
    };
    const result = await execute(deps, input());
    expect(result.outcome.outcome).toBe('refused');
    expect(tools.methods().filter((m) => m.startsWith('Input.'))).toEqual([]);
  });
  it('will not return the page text while a user controls the page', async () => {
    const { pages, deps, tools } = opened();
    pages.setUserControl(S, page, true);
    const result = await execute(deps, command({ kind: 'snapshot', max_chars: 4096 }));
    expect(result.outcome.outcome).toBe('refused');
    expect(tools.methods()).not.toContain('Accessibility.getFullAXTree');
  });
  it('waits for restoration and refuses to open an alternate page for closed targets', async () => {
    const { pages, deps } = setup();
    let checked = false;
    Object.assign(pages, {
      recoveryState: () => 'closed',
      ensureRecovered: async () => {
        checked = true;
        return 'closed';
      },
    });
    const result = await execute(deps, command({ kind: 'snapshot', max_chars: 4096 }));
    expect(checked).toBe(true);
    expect(result.outcome.outcome).toBe('refused');
    expect(pages.contents(S, page)).toBeUndefined();
  });
});
