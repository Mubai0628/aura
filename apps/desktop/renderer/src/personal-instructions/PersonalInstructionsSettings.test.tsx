import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { PersonalInstructionsView } from '@aura/contracts/generated';
import { PersonalInstructionsSettings } from './PersonalInstructionsSettings';
import { prefetchPersonalInstructions } from './instructions-cache';

const hash = { algorithm: 'blake3', hex: 'a1'.repeat(32) } as const;
const previous = { algorithm: 'blake3', hex: 'bc'.repeat(32) } as const;
const first: PersonalInstructionsView = {
  directory: 'D:/fixture/personal',
  content: 'Use the amber tray.',
  can_edit: true,
  hash,
  previous_hash: previous,
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test('a save conflict lets the user keep the draft or reload the external changes', async () => {
  const external = { ...first, content: 'The external edit.', hash: previous };
  const invoke = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: first })
    .mockResolvedValueOnce({ ok: false, error: { code: 'personal_instructions.conflict' } })
    .mockResolvedValueOnce({ ok: true, value: external });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<PersonalInstructionsSettings coreReady />);
  const user = userEvent.setup();
  const editor = await screen.findByDisplayValue(first.content!);
  await user.clear(editor);
  await user.type(editor, 'Draft from settings.');
  const save = screen.getByRole('button', { name: '保存' }) as HTMLButtonElement;
  await user.click(save);
  expect(invoke).toHaveBeenNthCalledWith(2, 'memory.instructions.save', {
    expected_hash: hash,
    content: 'Draft from settings.',
  });
  expect((await screen.findByRole('alert')).textContent).toContain('在外部有改动');
  await user.click(screen.getByRole('button', { name: '保留编辑' }));
  expect(screen.getByDisplayValue('Draft from settings.')).toBeTruthy();
  expect(save.disabled).toBe(true);
  expect(invoke).toHaveBeenCalledTimes(2);
  await user.click(screen.getByRole('button', { name: '重新载入' }));
  expect(await screen.findByDisplayValue(external.content!)).toBeTruthy();
  expect(invoke).toHaveBeenNthCalledWith(3, 'memory.instructions.get', {});
});

test('personal instructions warn about a credential and restore only after scope confirmation', async () => {
  const blocked: PersonalInstructionsView = {
    ...first,
    content: null,
    issue: { kind: 'secret', credential_kind: 'synthetic credential' },
  };
  const invoke = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: blocked })
    .mockResolvedValueOnce({ ok: true, value: { ...first, hash: previous, previous_hash: null } });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<PersonalInstructionsSettings coreReady />);
  const user = userEvent.setup();
  expect((await screen.findByRole('alert')).textContent).toContain('移除凭据');
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe('');
  await user.click(screen.getByRole('button', { name: '恢复上一次保存' }));
  const question = screen.getByRole('group', { name: '换回上一次保存的内容？' });
  expect(within(question).getByTitle(/AGENTS.md 和这里的编辑都会被换掉/u)).toBeTruthy();
  expect(invoke).toHaveBeenCalledTimes(1);
  await user.click(within(question).getByRole('button', { name: '恢复' }));
  expect(invoke).toHaveBeenNthCalledWith(2, 'memory.instructions.restore', {
    expected_hash: hash,
    previous_hash: previous,
  });
  expect(await screen.findByDisplayValue(first.content!)).toBeTruthy();
});

test('reloading over an edit that was not saved is asked first', async () => {
  const invoke = vi.fn().mockResolvedValue({ ok: true, value: first });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  render(<PersonalInstructionsSettings coreReady />);
  const user = userEvent.setup();
  await user.type(await screen.findByDisplayValue(first.content!), ' And more.');
  await user.click(screen.getByRole('button', { name: '重新载入' }));
  expect(invoke).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole('button', { name: '取消' }));
  expect(screen.getByDisplayValue(`${first.content} And more.`)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '重新载入' }));
  await user.click(screen.getByRole('button', { name: '放弃并重新载入' }));
  expect(await screen.findByDisplayValue(first.content!)).toBeTruthy();
  expect(invoke).toHaveBeenCalledTimes(2);
});

test('remounting with the same memory bridge shows cached instructions synchronously and refreshes external edits', async () => {
  const updated: PersonalInstructionsView = {
    ...first,
    content: 'Updated on disk.',
    hash: previous,
    previous_hash: hash,
  };
  let resolveSecond!: (value: { ok: true; value: PersonalInstructionsView }) => void;
  const invoke = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: first })
    .mockImplementationOnce(
      () =>
        new Promise<{ ok: true; value: PersonalInstructionsView }>((resolve) => {
          resolveSecond = resolve;
        }),
    );
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  const firstMount = render(<PersonalInstructionsSettings coreReady />);
  await screen.findByDisplayValue(first.content!);
  firstMount.unmount();

  render(<PersonalInstructionsSettings coreReady />);
  const cachedEditor = screen.getByRole('textbox') as HTMLTextAreaElement;
  expect(cachedEditor.value).toBe(first.content);
  expect(cachedEditor.disabled).toBe(false);

  resolveSecond({ ok: true, value: updated });
  expect(await screen.findByDisplayValue(updated.content!)).toBeTruthy();
});

test('prefetchPersonalInstructions populates the editor synchronously on first mount', async () => {
  const invoke = vi.fn().mockResolvedValue({ ok: true, value: first });
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  prefetchPersonalInstructions();
  await Promise.resolve();
  await Promise.resolve();

  render(<PersonalInstructionsSettings coreReady />);
  const editor = screen.getByRole('textbox') as HTMLTextAreaElement;
  expect(editor.value).toBe(first.content);
  expect(editor.disabled).toBe(false);
});

test('typing into a cached editor before a slow background refresh resolves keeps the draft', async () => {
  const updated: PersonalInstructionsView = {
    ...first,
    content: 'Remote edit that arrived later.',
    hash: previous,
    previous_hash: hash,
  };
  let resolveSecond!: (value: { ok: true; value: PersonalInstructionsView }) => void;
  const invoke = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, value: first })
    .mockImplementationOnce(
      () =>
        new Promise<{ ok: true; value: PersonalInstructionsView }>((resolve) => {
          resolveSecond = resolve;
        }),
    );
  vi.stubGlobal('aura', { v1: { memory: { invoke } } });
  const user = userEvent.setup();
  const firstMount = render(<PersonalInstructionsSettings coreReady />);
  await screen.findByDisplayValue(first.content!);
  firstMount.unmount();

  render(<PersonalInstructionsSettings coreReady />);
  const editor = screen.getByRole('textbox') as HTMLTextAreaElement;
  await user.type(editor, ' Local edit.');
  resolveSecond({ ok: true, value: updated });
  await Promise.resolve();
  await Promise.resolve();
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe(
    `${first.content} Local edit.`,
  );
});
