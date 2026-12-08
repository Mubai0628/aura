// @vitest-environment node
import { expect, test } from 'vitest';
import { writeProvider } from './s06-file-write-provider.mjs';
test('a conversation description request does not count as memory maintenance', async () => {
  const provider = await writeProvider({ path: 'unused', text: '' });
  try {
    const result = await fetch(`${provider.url}/chat/completions`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        messages: [
          { role: 'system', content: 'Return only JSON matching: GeneratedAgentDescription' },
        ],
        stream: true,
      }),
    });
    expect(await result.text()).toContain('[DONE]');
    expect(provider.requests).toEqual([]);
    expect(provider.maintenanceRequests).toEqual([]);
    expect(provider.errors).toEqual([]);
  } finally {
    await provider.close();
  }
});
