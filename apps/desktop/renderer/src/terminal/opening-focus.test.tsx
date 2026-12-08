import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { HostHarness } from './host-harness';
import { resetTerminalStoreForTests } from './store';
import { resetToolTabsForTests, toolTabs } from '../right-workspace/tool-tabs';
import { resetUiSettingsForTests } from '../ui-settings-store';

const { focus } = vi.hoisted(() => ({ focus: vi.fn() }));
vi.mock('./xterm-runtime', () => ({
  terminalEngine: () => ({ terminal: { focus, options: {} } }),
  mountTerminal: () => () => {},
  disposeTerminalEngine: vi.fn(),
}));
const session = 'ses_01ARZ3NDEKTSV4RRFFQ69G5FAV';
const terminal = 'term_0123456789abcdef0123456789abcdef';
const runtime = 'run_01ARZ3NDEKTSV4RRFFQ69G5FAV';
const view = {
  terminal_id: terminal,
  session_id: session,
  revision: '1',
  owner: 'user',
  controller: 'user',
  end: null,
};

/** A terminal API whose opening finishes when the test says so. */
function fixture() {
  let finish!: () => void;
  const response = new Promise((resolve) => {
    finish = () => resolve({ ok: true, value: view });
  });
  const api = {
    beginOpen: vi.fn(() => response),
    cancelOpen: vi.fn(async () => ({ ok: true, value: 'accepted' })),
    onOpening: vi.fn(() => () => {}),
    list: vi.fn(async () => ({ ok: true, value: { terminals: [], next_cursor: null } })),
    subscribe: vi.fn(async () => ({
      ok: true,
      value: {
        terminal_id: terminal,
        session_id: session,
        runtime_instance_id: runtime,
        start_offset: 0,
        next_offset: 0,
        data: '',
        truncated: false,
        end: null,
      },
    })),
    onState: vi.fn(),
    onOutput: vi.fn(),
    close: vi.fn(),
  };
  vi.stubGlobal('aura', {
    v1: {
      terminal: api,
      onCoreHealth: vi.fn(),
      getUiSettings: vi.fn(async () => ({
        ok: true,
        value: {
          revision: 1,
          settings: { show_debug_information: false, default_terminal: 'power_shell' },
          issue: null,
        },
      })),
    },
  });
  return { api, finish };
}

/** The conversation's composer beside the terminal tab, as a place the user can go on typing. */
function Page() {
  return (
    <>
      <textarea aria-label="输入消息" />
      <HostHarness session={session} />
    </>
  );
}

async function opening(f: ReturnType<typeof fixture>) {
  toolTabs.open(session, 'terminal');
  const page = render(<Page />);
  await vi.waitFor(() => expect(f.api.beginOpen).toHaveBeenCalledTimes(1));
  return page;
}

async function opened(f: ReturnType<typeof fixture>) {
  await act(async () => f.finish());
  await vi.waitFor(() => expect(toolTabs.get(session).tabs[0]?.terminalId).toBe(terminal));
  await act(async () => {
    await Promise.resolve();
  });
}

beforeEach(() => {
  focus.mockClear();
  resetToolTabsForTests();
  resetTerminalStoreForTests();
  resetUiSettingsForTests();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test('a terminal that opens while nobody does anything else takes the keyboard', async () => {
  const f = fixture();
  await opening(f);
  await opened(f);
  expect(focus).toHaveBeenCalled();
});

test('a terminal that finishes opening after the user went on typing elsewhere leaves the keyboard there', async () => {
  const f = fixture();
  const page = await opening(f);
  const composer = page.getByRole('textbox', { name: '输入消息' });
  fireEvent.pointerDown(composer);
  composer.focus();
  fireEvent.keyDown(composer, { key: '/' });
  await opened(f);
  expect(focus).not.toHaveBeenCalled();
});

test('a click inside the opening terminal itself still lets it take the keyboard', async () => {
  const f = fixture();
  const page = await opening(f);
  fireEvent.pointerDown(page.getByRole('region', { name: '终端' }));
  await opened(f);
  expect(focus).toHaveBeenCalled();
});
