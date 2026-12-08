import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { ProviderConfigurationView } from '../model-settings-types';
import { OwnProviders, ProviderDirectory } from './ProviderCards';

afterEach(cleanup);

const provider = (name: string, own = false): ProviderConfigurationView =>
  ({
    catalogModelCount: 7,
    configurationClass: 'manual_configuration',
    configuredEndpointCount: 0,
    endpoints: [],
    id: name,
    initials: 'P',
    localProvider: own ? { id: name } : undefined,
    models: [],
    name,
    source: 'models.dev',
  }) as unknown as ProviderConfigurationView;

const many = Array.from({ length: 40 }, (_, index) =>
  provider(`Provider ${String(index + 1).padStart(2, '0')}`),
);
const shown = () => screen.getAllByRole('button', { name: /^配置 / }).map((card) => card.ariaLabel);

test('the added providers stand in a row, one of them chosen, with a card to add another', async () => {
  const user = userEvent.setup();
  const onSelect = vi.fn();
  const onAdd = vi.fn();
  render(
    <OwnProviders
      addUnavailable={undefined}
      providers={[provider('Codex', true), provider('DeepSeek', true)]}
      selectedId="Codex"
      onAdd={onAdd}
      onSelect={onSelect}
    />,
  );
  expect(screen.getByRole('button', { name: 'Codex', pressed: true })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'DeepSeek', pressed: false }));
  expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: 'DeepSeek' }));
  await user.click(screen.getByRole('button', { name: '添加提供商' }));
  expect(onAdd).toHaveBeenCalledOnce();
});

test('no provider can be added while the settings cannot be written, and the card says why', () => {
  render(
    <OwnProviders
      addUnavailable="正在重新连接"
      providers={[]}
      selectedId={undefined}
      onAdd={vi.fn()}
      onSelect={vi.fn()}
    />,
  );
  const add = screen.getByRole<HTMLButtonElement>('button', { name: '添加提供商' });
  expect(add.disabled).toBe(true);
  expect(add.title).toBe('正在重新连接');
});

test('the catalog shows its first twenty-four until it is unfolded; pressing one opens it', async () => {
  const user = userEvent.setup();
  const onOpen = vi.fn();
  render(<ProviderDirectory providers={many} unavailable={undefined} onOpen={onOpen} />);
  expect(shown()).toHaveLength(24);
  await user.click(screen.getByRole('button', { name: '展开目录' }));
  expect(shown()).toHaveLength(40);
  await user.click(screen.getByRole('button', { name: '配置 Provider 40' }));
  expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ name: 'Provider 40' }));
  await user.click(screen.getByRole('button', { name: '收起目录' }));
  expect(shown()).toHaveLength(24);
});

test('a search looks through the whole catalog and counts what it found', async () => {
  const user = userEvent.setup();
  render(<ProviderDirectory providers={many} unavailable={undefined} onOpen={vi.fn()} />);
  const search = screen.getByRole('searchbox', { name: '搜索提供商' });
  await user.type(search, 'provider 1');
  expect(shown()).toHaveLength(10);
  expect(screen.getByText('10/40')).toBeTruthy();
  await user.type(search, 'x');
  expect(screen.getByRole('status').textContent).toBe('没有符合的提供商');
});

test('an unavailable catalog says so where its providers would be', () => {
  render(<ProviderDirectory providers={[]} unavailable="目录暂不可用" onOpen={vi.fn()} />);
  const directory = screen.getByRole('region', { name: '目录' });
  expect(within(directory).getByRole('status').textContent).toBe('目录暂不可用');
});
