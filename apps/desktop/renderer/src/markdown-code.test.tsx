import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { MarkdownBody } from './markdown-body';

afterEach(cleanup);

const writeClipboard = vi.fn(async () => ({ ok: true, value: { completed: true, message: '' } }));

test('a code block is copied as written, and says so', async () => {
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: { writeClipboard } } });
  render(<MarkdownBody text={'看：\n\n```rust\nfn main() {\n    run();\n}\n```\n\n`inline`'} />);
  // One block, one button; inline code has none.
  const copy = screen.getByRole('button', { name: '复制代码' });
  await userEvent.click(copy);
  expect(writeClipboard).toHaveBeenCalledWith({ text: 'fn main() {\n    run();\n}' });
  expect(await screen.findByRole('button', { name: '已复制' })).toBeTruthy();
});

test('a block that could not be copied says so on its button', async () => {
  writeClipboard.mockRejectedValueOnce(new Error('closed'));
  Object.defineProperty(window, 'aura', { configurable: true, value: { v1: { writeClipboard } } });
  render(<MarkdownBody text={'```\nls\n```'} />);
  await act(async () => screen.getByRole('button', { name: '复制代码' }).click());
  expect(screen.getByRole('button', { name: '没能复制，请重试' })).toBeTruthy();
});
