import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';

import { ProviderUploadLimitRow } from './ProviderUploadLimitRow';
import type { ProviderConnection } from './useProviderConnection';

afterEach(cleanup);

test('shows default 128 MiB limit, rejects out-of-range input, and saves a valid per-provider limit', async () => {
  const user = userEvent.setup();
  const setModelProviderUploadLimit = vi.fn(async () => ({
    ok: true as const,
    value: {
      changed: true,
      revision: '3',
      value: {
        id: 'prv_01ARZ3NDEKTSV4RRFFQ69G5FAV',
        display_name: 'DeepSeek',
        upload_limit_mib_per_minute: 256,
      },
    },
  }));
  const onSaved = vi.fn(async () => undefined);
  const onNotify = vi.fn();
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: { v1: { setModelProviderUploadLimit } },
  });

  const makeConnection = (savedLimit?: number) =>
    ({
      provider: {
        id: 'prv_deepseek',
        localProvider: {
          id: 'prv_01ARZ3NDEKTSV4RRFFQ69G5FAV',
          display_name: 'DeepSeek',
          endpoint_order: [],
          ...(savedLimit === undefined ? {} : { upload_limit_mib_per_minute: savedLimit }),
        },
        endpoints: [],
      },
      settings: { models_revision: '2' },
      busy: false,
      setBusy: vi.fn(),
      writesDisabled: false,
      onNotify,
      onSaved,
    }) as unknown as ProviderConnection;

  const { rerender } = render(<ProviderUploadLimitRow connection={makeConnection()} />);

  const input = screen.getByLabelText('每分钟上传上限') as HTMLInputElement;
  expect(input.value).toBe('128');

  await user.clear(input);
  await user.type(input, '8{Enter}');
  expect(input.getAttribute('aria-invalid')).toBe('true');
  expect(setModelProviderUploadLimit).not.toHaveBeenCalled();

  await user.clear(input);
  await user.type(input, '256{Enter}');
  expect(setModelProviderUploadLimit).toHaveBeenCalledWith({
    expected_revision: '2',
    provider_id: 'prv_01ARZ3NDEKTSV4RRFFQ69G5FAV',
    upload_limit_mib_per_minute: 256,
  });
  expect(onSaved).toHaveBeenCalledTimes(1);
  expect(onNotify).toHaveBeenCalledTimes(1);

  // External config update (such as settings recovery) reflects the updated value.
  rerender(<ProviderUploadLimitRow connection={makeConnection(512)} />);
  expect(input.value).toBe('512');
});
