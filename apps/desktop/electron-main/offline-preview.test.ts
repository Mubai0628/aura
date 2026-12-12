// @vitest-environment node
import { test, expect } from 'vitest';
import { OfflinePreviews } from './offline-preview.js';
import { PREVIEW_LIMIT } from '../shared/offline-preview.js';

test('offline previews have one-use URLs, bounded UTF-8 content and their own script sandbox', async () => {
  const preview = new OfflinePreviews();
  expect(preview.issue('字'.repeat(PREVIEW_LIMIT / 2)).ok).toBe(false);
  const issued = preview.issue('<button onclick="clicked()">go</button>');
  if (!issued.ok) throw new Error();
  const page = preview.serve(new Request(issued.url));
  expect(page.status).toBe(200);
  const policy = page.headers.get('content-security-policy')!;
  expect(policy).toContain('sandbox allow-scripts;');
  expect(policy).not.toContain('allow-same-origin');
  expect(policy).toContain("connect-src 'none'");
  expect(policy).toContain("frame-src 'none'");
  expect(await page.text()).toContain('onclick="clicked()"');
  expect(preview.serve(new Request(issued.url)).status).toBe(404);
});
