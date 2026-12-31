import { type ElectronApplication, type Page } from '@playwright/test';
import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { addAndTrust } from './l17/setup';
import { settingsPage } from './settings-page';

export async function selectFixtureNight(root: string, app: ElectronApplication, page: Page) {
  const plugin = join(root, 'fixture-night');
  await mkdir(plugin);
  await writeFile(
    join(plugin, 'aura-plugin.toml'),
    'schema_version = 2\nname = "fixture-night"\nversion = "0.1.0"\ndescription = "画布检查主题"\n',
  );
  await writeFile(
    join(plugin, 'theme.toml'),
    'title = "夜间画布"\nscheme = "dark"\n[colors]\ncanvas = "#202329"\nsurface = "#262a31"\nink = "#e9ecef"\nmuted = "#b4beca"\nline = "#555b63"\nsurface_muted = "#292d35"\nsurface_selected = "#374457"\nline_strong = "#747e89"\nquiet = "#a7b1bb"\naccent = "#9bbdff"\naccent_strong = "#b4d0ff"\naccent_soft = "#293647"\nwarning = "#e2b761"\nwarning_soft = "#3b3120"\nsuccess = "#95cba0"\nsuccess_soft = "#24382d"\ndanger = "#ec9999"\ndanger_soft = "#432d30"\nfocus = "#aacaef"\n',
  );
  await addAndTrust(app, page, plugin, 'fixture-night');
  const general = await settingsPage(page, '通用');
  await general.getByRole('combobox', { name: '主题' }).selectOption({ label: '夜间画布' });
}
