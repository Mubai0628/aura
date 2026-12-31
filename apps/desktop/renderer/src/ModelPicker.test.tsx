import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { ModelPicker, type ModelChoice } from './ModelPicker';
import { SUBMENU_DWELL_MS } from './model-submenu-aim';

// The providers first, each opening
// its own list of models beside it; both lists keep within a height and scroll.

afterEach(cleanup);

const codex = Array.from({ length: 13 }, (_, n) => ({
  id: `codex-${n}`,
  label: `gpt-${n}`,
  provider: 'Codex',
  detail: '1',
}));
const choices: ModelChoice[] = [
  { id: 'flash', label: 'DeepSeek V4 Flash', provider: 'DeepSeek', detail: 'DeepSeek Responses' },
  { id: 'pro', label: 'DeepSeek V4 Pro', provider: 'DeepSeek', detail: 'DeepSeek Responses' },
  ...codex,
];

const picker = (selectedId: string, onSelect = vi.fn(async () => {})) =>
  render(
    <ModelPicker
      onManageSettings={vi.fn()}
      onSelect={onSelect}
      state={{ choices, selectedId, loading: false }}
    />,
  );

test('the menu lists the providers; a provider opens its models beside it', async () => {
  const user = userEvent.setup();
  const onSelect = vi.fn(async () => {});
  picker('flash', onSelect);
  await user.click(screen.getByRole('button', { name: /DeepSeek V4 Flash/u }));
  const menu = screen.getByRole('menu', { name: '快速选择模型' });
  const providers = within(menu).getByRole('group', { name: '提供商' });
  expect(
    within(providers)
      .getAllByRole('menuitem')
      .map((item) => item.textContent),
  ).toEqual(['DeepSeek2', 'Codex13']);
  expect(providers.className).toContain('model-menu-scroll');
  // The provider of the model in use is open at first, with that model checked.
  const deepseek = screen.getByRole('menu', { name: 'DeepSeek 的模型' });
  expect(within(deepseek).getByRole('menuitemradio', { name: /DeepSeek V4 Flash/u })).toBeTruthy();
  expect(
    within(deepseek)
      .getByRole('menuitemradio', { name: /DeepSeek V4 Flash/u })
      .getAttribute('aria-checked'),
  ).toBe('true');
  await user.click(within(providers).getByRole('menuitem', { name: /Codex/u }));
  const models = screen.getByRole('menu', { name: 'Codex 的模型' });
  expect(models.className).toContain('model-menu-scroll');
  expect(within(models).getAllByRole('menuitemradio')).toHaveLength(13);
  expect(screen.queryByRole('menu', { name: 'DeepSeek 的模型' })).toBeNull();
  await user.click(within(models).getByRole('menuitemradio', { name: /gpt-7/u }));
  expect(onSelect).toHaveBeenCalledWith('codex-7');
});

test('pointing at a provider opens its models; the keyboard opens them too', async () => {
  const user = userEvent.setup();
  picker('flash');
  await user.click(screen.getByRole('button', { name: /DeepSeek V4 Flash/u }));
  await user.hover(screen.getByRole('menuitem', { name: /Codex/u }));
  expect(screen.getByRole('menu', { name: 'Codex 的模型' })).toBeTruthy();
  screen.getByRole('menuitem', { name: /DeepSeek/u }).focus();
  await user.keyboard('{ArrowRight}');
  expect(screen.getByRole('menu', { name: 'DeepSeek 的模型' })).toBeTruthy();
  expect(document.activeElement).toBe(
    screen.getByRole('menuitemradio', { name: /DeepSeek V4 Flash/u }),
  );
});

test('a single provider lists its models at once', async () => {
  const user = userEvent.setup();
  render(
    <ModelPicker
      onManageSettings={vi.fn()}
      onSelect={vi.fn(async () => {})}
      state={{ choices: choices.slice(0, 2), selectedId: 'pro', loading: false }}
    />,
  );
  await user.click(screen.getByRole('button', { name: /DeepSeek V4 Pro/u }));
  expect(screen.queryByRole('group', { name: '提供商' })).toBeNull();
  const menu = screen.getByRole('menu', { name: '快速选择模型' });
  expect(within(menu).getAllByRole('menuitemradio')).toHaveLength(2);
  expect(within(menu).getByRole('menuitem', { name: /管理模型/u })).toBeTruthy();
});

test('each provider lists configured models first, with both groups ordered by name', async () => {
  const user = userEvent.setup();
  render(
    <ModelPicker
      onManageSettings={vi.fn()}
      onSelect={vi.fn(async () => {})}
      state={{
        choices: [
          { id: 'image', label: 'GPT Image', provider: 'Codex', disabledReason: '需配置' },
          { id: 'sol', label: 'GPT 6.1 Sol', provider: 'Codex' },
          {
            id: 'flash-image',
            label: 'gemini Flash Image',
            provider: 'Codex',
            disabledReason: '需配置',
          },
          { id: 'astra', label: 'gpt 6 Astra', provider: 'Codex' },
          { id: 'sonnet', label: 'Claude Sonnet', provider: 'Anthropic' },
        ],
        selectedId: 'sol',
        loading: false,
      }}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'GPT 6.1 Sol' }));
  const menu = screen.getByRole('menu', { name: 'Codex 的模型' });
  expect(
    within(menu)
      .getAllByRole('menuitemradio')
      .map((item) => item.textContent),
  ).toEqual(['gpt 6 Astra', 'GPT 6.1 Sol', 'gemini Flash Image', 'GPT Image']);
  expect(within(menu).getByRole('menuitemradio', { name: 'gemini Flash Image' })).toHaveProperty(
    'disabled',
    true,
  );
});

// A model that did not switch says why, that the conversation keeps its model, and what to do.
test('a switch that failed says why and that the conversation keeps its model', async () => {
  const user = userEvent.setup();
  const onSelect = vi
    .fn<(id: string) => Promise<void>>()
    .mockRejectedValueOnce(
      Object.assign(new Error('Core request timed out'), { code: 'ipc.request_timeout' }),
    )
    .mockRejectedValueOnce(
      Object.assign(new Error('模型设置已在别处更新，请刷新后再试。'), {
        code: 'models.configuration.revision_conflict',
      }),
    );
  render(
    <ModelPicker
      onManageSettings={vi.fn()}
      onSelect={onSelect}
      state={{ choices: choices.slice(0, 2), selectedId: 'pro', loading: false }}
    />,
  );
  await user.click(screen.getByRole('button', { name: /DeepSeek V4 Pro/u }));
  await user.click(screen.getByRole('menuitemradio', { name: /DeepSeek V4 Flash/u }));
  expect(await screen.findByRole('alert')).toHaveProperty(
    'textContent',
    '模型没有切换（Aura Core 没有及时回复），这个会话仍使用原来的模型；请重新选择一次。',
  );
  await user.click(screen.getByRole('menuitemradio', { name: /DeepSeek V4 Flash/u }));
  expect(await screen.findByText(/刚刚在别处改过/u)).toHaveProperty(
    'textContent',
    '这个会话的模型刚刚在别处改过，这次没有切换；请看现在用的模型后再选。',
  );
});

test('opening a list that could not be read reads it again', async () => {
  const user = userEvent.setup();
  const retry = vi.fn();
  render(
    <ModelPicker
      onManageSettings={vi.fn()}
      onSelect={vi.fn(async () => {})}
      state={{ choices: [], loading: false, error: '模型列表没有读到。', retry }}
    />,
  );
  await user.click(screen.getByRole('button', { name: /选择模型/u }));
  expect(retry).toHaveBeenCalledOnce();
});

test('diagonal pointer movement inside safe triangle keeps tall submenu open until dwell or vertical exit', () => {
  vi.useFakeTimers();
  try {
    const multiChoices: ModelChoice[] = [
      { id: 'ds-1', label: 'DeepSeek Flash', provider: 'DeepSeek' },
      { id: 'oc-1', label: 'OpenCode Flash', provider: 'OpenCode Go' },
      ...Array.from({ length: 10 }, (_, n) => ({
        id: `oa-${n}`,
        label: `GPT-${n}`,
        provider: 'OpenAI',
      })),
    ];
    const originalRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.classList.contains('model-menu-anchor')) {
        return {
          left: 506,
          right: 716,
          top: 566,
          bottom: 598,
          width: 210,
          height: 32,
          x: 506,
          y: 566,
          toJSON: () => ({}),
        } as DOMRect;
      }
      if (this.classList.contains('model-submenu')) {
        return {
          left: 220,
          right: 500,
          top: 200,
          bottom: 560,
          width: 280,
          height: 360,
          x: 220,
          y: 200,
          toJSON: () => ({}),
        } as DOMRect;
      }
      if (this.classList.contains('model-popover')) {
        return {
          left: 506,
          right: 716,
          top: 400,
          bottom: 560,
          width: 210,
          height: 160,
          x: 506,
          y: 400,
          toJSON: () => ({}),
        } as DOMRect;
      }
      return originalRect.call(this);
    });
    vi.stubGlobal('innerWidth', 1200);
    vi.stubGlobal('innerHeight', 800);

    render(
      <ModelPicker
        onManageSettings={vi.fn()}
        onSelect={vi.fn(async () => {})}
        state={{ choices: multiChoices, selectedId: 'oa-0', loading: false }}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: 'GPT-0' }));
    expect(screen.getByRole('menu', { name: 'OpenAI 的模型' })).toBeTruthy();

    const openaiRow = screen.getByRole('menuitem', { name: /OpenAI/u });
    const opencodeRow = screen.getByRole('menuitem', { name: /OpenCode Go/u });
    const deepseekRow = screen.getByRole('menuitem', { name: /DeepSeek/u });

    // Start pointer on OpenAI, then travel diagonally up-left across OpenCode Go and DeepSeek.
    fireEvent.mouseEnter(openaiRow, { clientX: 600, clientY: 500 });
    fireEvent.mouseEnter(opencodeRow, { clientX: 560, clientY: 460 });
    expect(screen.getByRole('menu', { name: 'OpenAI 的模型' })).toBeTruthy();

    fireEvent.mouseEnter(deepseekRow, { clientX: 525, clientY: 420 });
    expect(screen.getByRole('menu', { name: 'OpenAI 的模型' })).toBeTruthy();

    // Reaching the submenu cancels the pending dwell switch.
    fireEvent.mouseEnter(document.querySelector('.model-submenu')!);
    act(() => {
      vi.advanceTimersByTime(SUBMENU_DWELL_MS + 50);
    });
    expect(screen.getByRole('menu', { name: 'OpenAI 的模型' })).toBeTruthy();

    // Pausing inside the aim cone past SUBMENU_DWELL_MS switches to the hovered provider.
    fireEvent.mouseEnter(openaiRow, { clientX: 600, clientY: 500 });
    fireEvent.mouseEnter(opencodeRow, { clientX: 560, clientY: 460 });
    act(() => {
      vi.advanceTimersByTime(SUBMENU_DWELL_MS);
    });
    expect(screen.getByRole('menu', { name: 'OpenCode Go 的模型' })).toBeTruthy();

    // Straight vertical movement switches immediately without waiting for dwell.
    fireEvent.mouseEnter(deepseekRow, { clientX: 560, clientY: 420 });
    expect(screen.getByRole('menu', { name: 'DeepSeek 的模型' })).toBeTruthy();
  } finally {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});
