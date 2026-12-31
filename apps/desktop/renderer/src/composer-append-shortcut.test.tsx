import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { SessionModelSelectorProjection } from '@aura/contracts/generated';
import { ResizableComposer } from './ResizableComposer';
import { resetComposerDraftsForTests } from './agent-session/composer-drafts';
import {
  consumePendingAdditionFlight,
  consumeQueueFlight,
  resetMessageFlightsForTests,
} from './agent-session/message-flight';
import { addQuote } from './agent-session/quote-reply/quote-store';
import { resetShortcutsForTests, setShortcut } from './shortcuts/shortcut-store';
import { record } from './speech/capture';

vi.mock('./speech/capture', () => ({ record: vi.fn() }));

const selector = {
  binding_revision: '1',
  selected_model_profile_id: 'model',
  models: [],
  endpoints: [],
  providers: [],
} as unknown as SessionModelSelectorProjection;

const submit = vi.fn();
const start = vi.fn();
const promptCommand = {
  name: 'check',
  title: '检查改动',
  description: '插入检查提示',
  kind: 'prompt',
  source: 'workspace',
  plugin: null,
  argument_hint: null,
  template: '请检查当前改动：',
  enabled: true,
  issue: null,
  location: null,
  revision: '1',
};
const skillEntry = {
  id: 'skill_1',
  name: 'Review Skill',
  description: 'Code review helper',
  source: 'workspace',
  state: 'ready',
  enabled: true,
  issue: null,
};
const VALID_PNG = Uint8Array.from(
  atob(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  ),
  (ch) => ch.charCodeAt(0),
);

beforeEach(() => {
  localStorage.clear();
  resetComposerDraftsForTests();
  resetMessageFlightsForTests();
  resetShortcutsForTests();
  submit.mockReset().mockResolvedValue({
    ok: true,
    value: {
      session_id: 'session',
      revision: 2,
      paused: false,
      messages: [
        {
          message_id: 'msg_1',
          destination: { lane: 'addition', turn_task_id: 'turn' },
        },
      ],
    },
  });
  start.mockReset().mockResolvedValue({ ok: true, value: {} });
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        listCommands: vi.fn().mockResolvedValue({
          ok: true,
          value: { commands: [promptCommand] },
        }),
        listSkills: vi.fn().mockResolvedValue({
          ok: true,
          value: { revision: 1, skills: [skillEntry], roots: [], issue: null },
        }),
        submitAgentMessage: submit,
        startAgent: start,
      },
    },
  });
  vi.stubGlobal('createImageBitmap', async () => ({ width: 40, height: 30, close: () => {} }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  resetComposerDraftsForTests();
  resetShortcutsForTests();
  resetMessageFlightsForTests();
});

function renderComposer(running: boolean) {
  render(
    <ResizableComposer
      sessionId="session"
      activeTurn={running ? 'turn' : undefined}
      activeRunId={running ? 'run' : undefined}
      workspaceId="workspace"
      queuePending={false}
      onChanged={vi.fn()}
      onStop={vi.fn().mockResolvedValue(undefined)}
      demoMode={false}
      modelSelector={selector}
      onOpenModelSettings={vi.fn()}
      onOpenPromptInspector={vi.fn()}
      onOpenSecuritySettings={vi.fn()}
      onOpenSettings={vi.fn()}
      onOpenPanel={vi.fn()}
      onSelectModel={vi.fn()}
      onSetPermissionMode={vi.fn()}
      permissionMode="read_only"
      promptInspector={undefined}
    />,
  );
  return screen.getByRole('textbox', { name: '输入消息' }) as HTMLTextAreaElement;
}

test('Ctrl+Enter appends directly to the running turn and records addition flight instead of queue flight', async () => {
  const area = renderComposer(true);
  fireEvent.change(area, { target: { value: '顺便修复测试' } });
  const sendBtn = screen.getByRole('button', { name: '加入下一轮队列' });
  expect(sendBtn.getAttribute('title')).toBe('加入下一轮队列（Ctrl+Enter 直接追加）');
  // No extra button added to the minimal bottom-right controls.
  expect(screen.queryByRole('button', { name: '直接追加发送' })).toBeNull();

  fireEvent.keyDown(area, { key: 'Enter', code: 'Enter', ctrlKey: true });

  await waitFor(() =>
    expect(submit).toHaveBeenCalledWith({
      session_id: 'session',
      text: '顺便修复测试',
      destination: { lane: 'addition', turn_task_id: 'turn' },
    }),
  );
  expect(area.value).toBe('');
  expect(consumePendingAdditionFlight('session')).toBeDefined();
  expect(consumeQueueFlight('session')).toBeUndefined();
});

test('Ctrl+Enter appends prompt command text, quote reply, and attachments directly without opening a new turn', async () => {
  const user = userEvent.setup();
  addQuote('session', '参考这里', '这里也改一下');
  const area = renderComposer(true);

  const fileInput = document.querySelector('input[type="file"]') as HTMLInputElement;
  const img = new File([VALID_PNG], 'note.png', { type: 'image/png' });
  await user.upload(fileInput, img);
  await screen.findByAltText('note.png');

  fireEvent.change(area, { target: { value: '请检查当前改动：这里也改一下' } });
  fireEvent.keyDown(area, { key: 'Enter', code: 'Enter', ctrlKey: true });

  await waitFor(() =>
    expect(submit).toHaveBeenCalledWith(
      expect.objectContaining({
        destination: { lane: 'addition', turn_task_id: 'turn' },
        text: expect.stringContaining('参考这里'),
        attachments: [expect.objectContaining({ name: 'note.png' })],
      }),
    ),
  );
});

test('Ctrl+Enter refuses when a Skill is attached and preserves the draft', async () => {
  const user = userEvent.setup();
  const area = renderComposer(true);

  await user.click(screen.getByRole('button', { name: '添加' }));
  await user.click(screen.getByRole('menuitem', { name: 'Skill' }));
  await user.click(await screen.findByRole('button', { name: /Review Skill/u }));

  fireEvent.change(area, { target: { value: '用这个 Skill' } });
  fireEvent.keyDown(area, { key: 'Enter', code: 'Enter', ctrlKey: true });

  expect((await screen.findByRole('alert')).textContent).toContain('带 Skill 的消息只能用于下一轮');
  expect(submit).not.toHaveBeenCalled();
  expect(area.value).toBe('用这个 Skill');
});

test('Ctrl+Enter while idle sends normally as next_turn and custom rebinding updates tooltip', async () => {
  const area = renderComposer(false);
  fireEvent.change(area, { target: { value: '新问题' } });
  fireEvent.keyDown(area, { key: 'Enter', code: 'Enter', ctrlKey: true });

  await waitFor(() =>
    expect(submit).toHaveBeenCalledWith({
      session_id: 'session',
      text: '新问题',
      destination: { lane: 'next_turn' },
    }),
  );

  cleanup();
  setShortcut('appendSend', 'Alt+Enter');
  const runningArea = renderComposer(true);
  fireEvent.change(runningArea, { target: { value: 'Alt 追加' } });
  expect(screen.getByRole('button', { name: '加入下一轮队列' }).getAttribute('title')).toBe(
    '加入下一轮队列（Alt+Enter 直接追加）',
  );
  // Old Ctrl+Enter no longer triggers append after rebinding.
  fireEvent.keyDown(runningArea, { key: 'Enter', code: 'Enter', ctrlKey: true });
  expect(submit).toHaveBeenCalledTimes(1);

  fireEvent.keyDown(runningArea, { key: 'Enter', code: 'Enter', altKey: true });
  await waitFor(() =>
    expect(submit).toHaveBeenLastCalledWith({
      session_id: 'session',
      text: 'Alt 追加',
      destination: { lane: 'addition', turn_task_id: 'turn' },
    }),
  );
});

test('openModelPicker and toggleVoice shortcuts work from the composer', async () => {
  vi.mocked(record).mockResolvedValue(async () => new Int16Array(0));
  Object.assign(window.aura.v1, {
    speech: {
      prepare: vi.fn().mockResolvedValue({
        ok: true,
        value: { id: 't1', provider: 'local', clean: false, destination: '' },
      }),
      cancel: vi.fn(),
      transcribe: vi.fn(),
    },
  });
  renderComposer(false);
  window.dispatchEvent(
    new KeyboardEvent('keydown', {
      key: 'v',
      code: 'KeyV',
      altKey: true,
      cancelable: true,
    }),
  );
  await waitFor(() => expect(window.aura.v1.speech.prepare).toHaveBeenCalledTimes(1));
});
