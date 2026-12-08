import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { NumberRow } from './NumberRow';

afterEach(cleanup);

function setup(saved = true) {
  const onSave = vi.fn(async () => saved);
  render(<NumberRow max={32} min={1} name="同时调用" unit="个" value={4} onSave={onSave} />);
  return { field: screen.getByRole<HTMLInputElement>('spinbutton'), onSave };
}

test('a number is saved when the field is left or Enter is pressed, and only when it changed', async () => {
  const { field, onSave } = setup();
  await userEvent.clear(field);
  await userEvent.type(field, '8{Enter}');
  expect(onSave).toHaveBeenCalledWith(8);
  await userEvent.clear(field);
  await userEvent.type(field, '4');
  await userEvent.tab();
  expect(onSave).toHaveBeenCalledTimes(1);
});

test('a number out of its range is marked and not saved; Escape brings the saved one back', async () => {
  const { field, onSave } = setup();
  for (const wrong of ['64', '1.5']) {
    await userEvent.clear(field);
    await userEvent.type(field, `${wrong}{Enter}`);
    expect(field.getAttribute('aria-invalid')).toBe('true');
  }
  expect(onSave).not.toHaveBeenCalled();
  await userEvent.keyboard('{Escape}');
  expect(field.value).toBe('4');
  expect(field.getAttribute('aria-invalid')).toBeNull();
});

test('a field left empty shows the saved number again', async () => {
  const { field, onSave } = setup();
  await userEvent.clear(field);
  await userEvent.tab();
  expect(field.value).toBe('4');
  expect(onSave).not.toHaveBeenCalled();
});

test('a number that was refused stays, marked, and goes again only with Enter', async () => {
  const { field, onSave } = setup(false);
  await userEvent.clear(field);
  await userEvent.type(field, '8{Enter}');
  expect(onSave).toHaveBeenCalledTimes(1);
  expect(field.value).toBe('8');
  expect(field.getAttribute('aria-invalid')).toBe('true');
  await userEvent.tab();
  expect(onSave).toHaveBeenCalledTimes(1);
  await userEvent.click(field);
  await userEvent.keyboard('{Enter}');
  expect(onSave).toHaveBeenCalledTimes(2);
});
