import { SmallDialog } from '../ui/SmallDialog';
import { cleanup, waitFor, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import type { PluginView } from '@aura/contracts/generated';
import { PluginOptions } from './PluginOptions';

afterEach(cleanup);

// A secret setting saved with nothing typed asks for it instead of doing nothing.

test('saving an empty secret setting asks for it and sends nothing', () => {
  const onSetSecret = vi.fn();
  const plugin = {
    options: [
      {
        option: { key: 'secret', title: 'App Secret', kind: 'secret', required: true },
        set: false,
      },
    ],
  } as unknown as PluginView;
  render(
    <PluginOptions
      plugin={plugin}
      busy={false}
      onSaveText={vi.fn()}
      onSetSecret={onSetSecret}
      onClearSecret={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '保存 App Secret' }));
  expect(screen.getByRole('alert').textContent).toBe('请先填写 App Secret。');
  expect(onSetSecret).not.toHaveBeenCalled();
});
test('saving from a plugin close prompt waits for the actual settings result', async () => {
  const onClose = vi.fn(),
    save = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  const plugin = {
    options: [{ option: { kind: 'text', key: 'site', title: '站点' }, text: 'old' }],
  } as unknown as PluginView;
  render(
    <SmallDialog title="插件" onClose={onClose}>
      <PluginOptions
        plugin={plugin}
        busy={false}
        onSaveText={save}
        onSetSecret={vi.fn()}
        onClearSecret={vi.fn()}
      />
    </SmallDialog>,
  );
  const input = screen.getByRole('textbox');
  fireEvent.change(input, { target: { value: 'new' } });
  for (let i = 1; i <= 2; i++) {
    fireEvent.keyDown(input, { key: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: '保存并离开' }));
    await waitFor(() => expect(screen.queryByText('保存更改？')).toBeNull());
    expect(save).toHaveBeenCalledWith({ site: 'new' });
    expect(onClose).toHaveBeenCalledTimes(i - 1);
  }
});
