import { test, expect } from 'vitest';
import { tidySpeech } from './cleanup';
test('tidy bilingual pauses without changing versions, amounts or short emphases', () => {
  expect(tidySpeech('嗯，打开 Aura，打开 Aura，um check v2.2。')).toBe('打开 Aura，check v2.2。');
  expect(tidySpeech('很好，很好。10，10，AIOJ foo_bar.exe')).toBe(
    '很好，很好。10，10，AIOJ foo_bar.exe',
  );
  expect(tidySpeech('嗯，')).toBe('嗯，');
});
