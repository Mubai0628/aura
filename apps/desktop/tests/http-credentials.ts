import { expect, type Page } from '@playwright/test';

/** The dialog with the keys http.request may send, opened from the tools page, and its list. */
export async function openHttpCredentials(page: Page) {
  await page.getByRole('button', { name: '管理 HTTP 凭据', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'HTTP 凭据', exact: true });
  const keys = dialog.getByRole('region', { name: '凭据', exact: true });
  await expect(keys).toHaveAttribute('aria-busy', 'false');
  return { dialog, keys };
}

type Keys = Awaited<ReturnType<typeof openHttpCredentials>>['keys'];

/** Types a new key with the sites it may go to and waits until Core has kept it. */
export async function addHttpCredential(keys: Keys, name: string, secret: string, sites?: string) {
  await keys.getByLabel('名称', { exact: true }).fill(name);
  await keys.getByLabel('密钥', { exact: true }).fill(secret);
  if (sites) await keys.getByLabel('允许网站', { exact: true }).fill(sites);
  await keys.getByRole('button', { name: '添加凭据', exact: true }).click();
  await expect(keys.getByRole('status')).toHaveText('已保存。');
  await expect(keys.getByLabel('密钥', { exact: true })).toHaveValue('');
}

/** Switches on the key http.request sends. */
export async function useHttpCredential(keys: Keys, name: string) {
  const use = keys.getByRole('switch', { name: `使用 ${name}`, exact: true });
  await use.click();
  await expect(use).toBeChecked();
}
