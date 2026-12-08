import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, test, vi } from 'vitest';
import type { ModelSettingsProjection } from '@aura/contracts/generated';
import { App } from './App';
import {
  ANTHROPIC_PROVIDER_ID,
  installAppTestEnvironment,
  MODEL_ENDPOINT_ID,
  MODEL_PROFILE_ID,
  modelSettingsProjection,
  SECOND_MODEL_ENDPOINT_ID,
  SECOND_MODEL_PROFILE_ID,
} from './app-test-fixtures';

installAppTestEnvironment();

const NEEDS_LIMIT_ID = 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAX';
const READY_ID = 'mdl_01ARZ3NDEKTSV4RRFFQ69G5FAY';

/** One connection with three models: two ready to use, one still needing its output limit. */
function threeModels(): ModelSettingsProjection {
  const projection = structuredClone(modelSettingsProjection) as ModelSettingsProjection;
  const original = projection.registry.models[MODEL_PROFILE_ID]!;
  projection.registry.models[NEEDS_LIMIT_ID] = {
    ...structuredClone(original),
    catalog: null,
    display_name: 'gpt-image-2',
    id: NEEDS_LIMIT_ID,
    provider_model_name: 'gpt-image-2',
  };
  projection.registry.models[READY_ID] = {
    ...structuredClone(original),
    display_name: 'Luna',
    id: READY_ID,
    provider_model_name: 'gpt-6-luna',
  };
  projection.registry.endpoints[MODEL_ENDPOINT_ID]!.model_order = [
    READY_ID,
    NEEDS_LIMIT_ID,
    MODEL_PROFILE_ID,
  ];
  return projection;
}

/** The three and three more: with this many there is a search field. */
function sixModels(): ModelSettingsProjection {
  const projection = threeModels();
  for (const last of ['1', '2', '3']) {
    const id = `${READY_ID.slice(0, -1)}${last}`;
    projection.registry.models[id] = {
      ...structuredClone(projection.registry.models[MODEL_PROFILE_ID]!),
      display_name: `terra-${last}`,
      id,
      provider_model_name: `terra-${last}`,
    };
    projection.registry.endpoints[MODEL_ENDPOINT_ID]!.model_order.push(id);
  }
  return projection;
}

/** Besides OpenAI's three, Anthropic with one connection and two models, one of them ready. */
function twoProviders(): ModelSettingsProjection {
  const projection = threeModels();
  const openai = projection.registry.endpoints[MODEL_ENDPOINT_ID]!;
  projection.registry.endpoints[SECOND_MODEL_ENDPOINT_ID] = {
    ...structuredClone(openai),
    display_name: 'Anthropic 主连接',
    id: SECOND_MODEL_ENDPOINT_ID,
    model_order: [SECOND_MODEL_PROFILE_ID, `${SECOND_MODEL_PROFILE_ID.slice(0, -1)}Z`],
    provider_id: ANTHROPIC_PROVIDER_ID,
    slug: 'anthropic-main',
  };
  const ready = projection.registry.models[MODEL_PROFILE_ID]!;
  projection.registry.models[SECOND_MODEL_PROFILE_ID] = {
    ...structuredClone(ready),
    display_name: 'Claude Sonnet',
    endpoint_id: SECOND_MODEL_ENDPOINT_ID,
    id: SECOND_MODEL_PROFILE_ID,
    provider_model_name: 'claude-sonnet',
  };
  const unready = `${SECOND_MODEL_PROFILE_ID.slice(0, -1)}Z`;
  projection.registry.models[unready] = {
    ...structuredClone(ready),
    catalog: null,
    display_name: 'claude-draft',
    endpoint_id: SECOND_MODEL_ENDPOINT_ID,
    id: unready,
    provider_model_name: 'claude-draft',
  };
  projection.registry.provider_order.push(ANTHROPIC_PROVIDER_ID);
  projection.registry.providers[ANTHROPIC_PROVIDER_ID] = {
    ...structuredClone(projection.registry.providers[openai.provider_id]!),
    display_name: 'Anthropic',
    endpoint_order: [SECOND_MODEL_ENDPOINT_ID],
    id: ANTHROPIC_PROVIDER_ID,
    slug: 'anthropic',
    source: { catalog_provider_id: 'anthropic', type: 'models_dev' },
  };
  return projection;
}

async function openModels(projection: ModelSettingsProjection = threeModels()) {
  vi.mocked(window.aura.v1.getModelSettings).mockResolvedValue({ ok: true, value: projection });
  const user = userEvent.setup();
  const view = render(<App />);
  await user.click(screen.getByRole('button', { name: '设置' }));
  const section = await screen.findByRole('region', { name: 'OpenAI 的模型' });
  await within(section).findAllByText('gpt-image-2');
  const shown = () =>
    within(section)
      .queryAllByRole('listitem')
      .map((card) => card.querySelector('.item strong')?.textContent);
  return { section, shown, user, unmount: view.unmount };
}

describe('the models of a provider, filtered', () => {
  test('只看已配置 leaves the models ready to use and counts what is shown', async () => {
    const { section, shown, user } = await openModels();
    expect(shown()).toEqual(['gpt-5.6-sol', 'gpt-image-2', 'Luna']);
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toEqual(['gpt-5.6-sol', 'Luna']);
    expect(within(section).getByText('2/3')).toBeTruthy();
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toHaveLength(3);
    expect(within(section).getByText('3', { selector: 'b' })).toBeTruthy();
  });

  test('a short list has no search field', async () => {
    const { section } = await openModels();
    expect(within(section).queryByRole('searchbox')).toBeNull();
  });

  test('搜索 matches a model by its name or its model id', async () => {
    const { section, shown, user } = await openModels(sixModels());
    const search = within(section).getByRole('searchbox', { name: '搜索模型' });
    await user.type(search, 'LUNA');
    expect(shown()).toEqual(['Luna']);
    await user.clear(search);
    await user.type(search, 'image');
    expect(shown()).toEqual(['gpt-image-2']);
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toEqual([]);
    expect(within(section).getByText('没有符合的模型')).toBeTruthy();
  });

  test('orders display names naturally in both the full and configured lists', async () => {
    const projection = threeModels();
    projection.registry.models[READY_ID]!.display_name = 'Model 10';
    projection.registry.models[MODEL_PROFILE_ID]!.display_name = 'model 2';
    const { section, shown, user } = await openModels(projection);
    expect(shown()).toEqual(['gpt-image-2', 'model 2', 'Model 10']);
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toEqual(['model 2', 'Model 10']);
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toEqual(['gpt-image-2', 'model 2', 'Model 10']);
  });

  test("只看已配置 is each provider's own, shared by its connections", async () => {
    const { section, shown, user } = await openModels(twoProviders());
    const onlyReady = () => screen.getByRole('button', { name: '只看已配置' });
    const cards = (region: HTMLElement) =>
      within(region)
        .queryAllByRole('listitem')
        .map((card) => card.querySelector('.item strong')?.textContent);
    await user.click(within(section).getByRole('button', { name: '只看已配置' }));
    expect(shown()).toEqual(['gpt-5.6-sol', 'Luna']);
    await user.click(screen.getByRole('button', { name: 'Anthropic' }));
    const anthropic = await screen.findByRole('region', { name: 'Anthropic 的模型' });
    expect(onlyReady().getAttribute('aria-pressed')).toBe('false');
    expect(cards(anthropic)).toEqual(['Claude Sonnet', 'claude-draft']);
    await user.click(screen.getByRole('button', { name: 'OpenAI' }));
    const openai = await screen.findByRole('region', { name: 'OpenAI 的模型' });
    expect(onlyReady().getAttribute('aria-pressed')).toBe('true');
    expect(cards(openai)).toEqual(['gpt-5.6-sol', 'Luna']);
  });

  test('remembers the provider and its filter through settings navigation and a fresh mount', async () => {
    const { user, unmount } = await openModels(twoProviders());
    const configured = () => screen.getByRole('button', { name: '只看已配置' });
    await user.click(screen.getByRole('button', { name: 'Anthropic' }));
    await user.click(configured());
    await user.click(screen.getByRole('button', { name: /^通用$/u }));
    await user.click(screen.getByRole('button', { name: /^模型$/u }));
    expect(screen.getByRole('region', { name: 'Anthropic 的模型' })).toBeTruthy();
    expect(configured().getAttribute('aria-pressed')).toBe('true');
    unmount();
    const next = render(<App />);
    await user.click(screen.getByRole('button', { name: '设置' }));
    await screen.findByRole('region', { name: 'Anthropic 的模型' });
    expect(configured().getAttribute('aria-pressed')).toBe('true');
    await user.click(configured());
    next.unmount();
    render(<App />);
    await user.click(screen.getByRole('button', { name: '设置' }));
    await screen.findByRole('region', { name: 'Anthropic 的模型' });
    expect(configured().getAttribute('aria-pressed')).toBe('false');
  });
});
