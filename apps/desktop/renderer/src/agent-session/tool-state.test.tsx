import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';
import { ToolState } from './ToolActivity';

afterEach(cleanup);

const seen = (text: string, brief: string) => {
  render(<ToolState brief={brief} text={text} tone="unknown" />);
  return !screen.getByText(text).classList.contains('sr-only');
};

test('the state’s word is not shown again when the line beside it says the same', () => {
  expect(seen('目标不存在', '目标不存在：notes.md')).toBe(false);
  // Both say it did not run; the line says why.
  expect(seen('你拒绝了，未执行', '未执行：你拒绝了')).toBe(false);
});

test('a state the line beside it does not give is shown', () => {
  expect(seen('执行失败', '退出码 1')).toBe(true);
  expect(seen('超时，未执行', '')).toBe(true);
});
