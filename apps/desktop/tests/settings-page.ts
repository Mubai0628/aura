import { expect, type Page } from '@playwright/test';

/** The settings page `name`, opened from the conversation or from another settings page. */
export async function settingsPage(page: Page, name: string) {
  const navigation = page.getByRole('navigation', { name: '设置分类' });
  if (!(await navigation.isVisible()))
    await page.getByRole('button', { name: '设置', exact: true }).click();
  await navigation.getByRole('button', { name, exact: true }).click();
  const shown = page.locator('.settings-page');
  await expect(shown.getByRole('heading', { level: 2, name, exact: true })).toBeVisible();
  return shown;
}
