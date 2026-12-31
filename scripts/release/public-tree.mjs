// What the public repository carries from a commit of this one: the source, the build and test
// tooling, the resources and fixtures, and the public documents. Development records stay here:
// planning documents and reports, the per-stage contract ledgers and stage gates, host-preparation
// and test-machine scripts. Files under public/ are placed over the tree (README, AGENTS.md, the
// changelog, the security policy, the CI workflow).

export const OVERLAY = 'public/';
const DOCUMENTATION_ARCHIVE = /^docs\/archive(?:\/|$)/iu;

const ROOT_FILES = new Set([
  '.cargo/config.toml',
  '.editorconfig',
  '.gitattributes',
  '.gitignore',
  '.node-version',
  '.npmrc',
  '.nvmrc',
  '.prettierignore',
  'Cargo.lock',
  'Cargo.toml',
  'LICENSE',
  'clippy.toml',
  'eslint.config.mjs',
  'package.json',
  'pnpm-lock.yaml',
  'pnpm-workspace.yaml',
  'prettier.config.mjs',
  'rust-toolchain.toml',
  'rustfmt.toml',
  'tsconfig.base.json',
]);

const INCLUDE = [
  /^(crates|apps|packages|xtask|resources|fixtures|runtimes|scripts)\//u,
  /^docs\/(user|dev|examples|reference)\//u,
];

/** Paths inside the included folders that stay in the development repository, with why. */
export const EXCLUDE = [
  [DOCUMENTATION_ARCHIVE, 'private documentation archive'],
  // Per-stage contract ledgers and the gates that read them; contract-baseline.mjs replaces them.
  [/^scripts\/architecture\/[^/]*-contract-migration(\.test)?\.mjs$/u, 'stage contract ledger'],
  [
    /^scripts\/architecture\/(check-r0\d-contracts|check-s07-contracts|check-network-policy-contracts|check-contract-migration|snapshot|contract-test-history)\.mjs$/u,
    'stage contract gate',
  ],
  // Host-preparation and test-machine operation. Public are the files a build embeds and the
  // preparation of the pinned PowerShell a release carries.
  [
    /^scripts\/r06\/(?!(egress\/(invoke-probe\.ps1|dns-api\.cs|token-api\.cs|winhttp-api\.cs)|dns-probe-native\.ps1|network-experiment-probe\.ps1|prepare-runtime\.ps1|common\.ps1|runtime-package\.ps1|record-store\.ps1)$)/u,
    'host-preparation script',
  ],
  [/^scripts\/execution\/(?!execution-binding(\.test)?\.mjs$)/u, 'test-machine operation script'],
  [
    /^scripts\/(launch-clean-p05-acceptance|collect-dev-execution-binding-evidence|release-context-binding\.test|execution-image-build\.test)\.mjs$/u,
    'development acceptance helper',
  ],
  [/^apps\/desktop\/vite\.acceptance\.config\.ts$/u, 'development acceptance build'],
  [
    /^apps\/desktop\/tests\/(l13-3-[^/]*\.spec\.ts|l13-3\/)/u,
    'needs a locally built media host and isolated Core',
  ],
  // These checks launch the private two-generation desktop and browser fixtures.
  [/^apps\/desktop\/tests\/browser-site-controls\.spec\.mjs$/u, 'isolated browser site fixture'],
  [
    /^crates\/aura-launcher\/src\/data_backup_browser_tests\.rs$/u,
    'paired desktop upgrade fixture',
  ],
  // Measurements on a development Core and recorded model answers.
  [
    /^apps\/desktop\/tests\/memory-(canvas-ipc|online-calibration|release-canvas|release-import)\.spec\.mjs$/u,
    'development memory measurement',
  ],
];

/** Whether a tracked path of the development repository goes to the public tree. */
export function isPublic(path) {
  if (path.startsWith(OVERLAY)) return false;
  if (!ROOT_FILES.has(path) && !INCLUDE.some((rule) => rule.test(path))) return false;
  return !EXCLUDE.some(([rule]) => rule.test(path));
}

/** The final paths and their sources, with public documents taking precedence. */
export function selectPublicFiles(entries) {
  const selected = new Map(entries.filter(([path]) => isPublic(path)));
  for (const [path, source] of entries) {
    if (!path.startsWith(OVERLAY)) continue;
    const destination = path.slice(OVERLAY.length);
    if (!DOCUMENTATION_ARCHIVE.test(destination)) selected.set(destination, source);
  }
  return selected;
}

/** Rewrites of exported files, by path; each gets the text and the set of exported paths. */
export const TRANSFORMS = {
  // Keep every ordinary Launcher test. Only the paired desktop module is private.
  'crates/aura-launcher/src/data_backup.rs': (text) => {
    const eol = text.includes('\r\n') ? '\r\n' : '\n';
    const paired = [
      '#[cfg(test)]',
      '#[path = "data_backup_browser_tests.rs"]',
      'mod browser_tests;',
      '',
    ].join(eol);
    const result = text.replace(paired, '');
    if (result.includes('data_backup_browser_tests.rs'))
      throw new Error('Review the Launcher paired desktop module declaration before export');
    return result;
  },
  'package.json': (text) => {
    const value = JSON.parse(text);
    for (const name of ['dev:acceptance', 'dev:acceptance:install']) delete value.scripts[name];
    return `${JSON.stringify(value, null, 2)}\n`;
  },
  // The size check reads only the ceilings; files that are not exported have none to keep. A
  // capped crate's ceiling stays: the exported crate holds at most the lines it counts here.
  'scripts/architecture/file-size-baseline.json': (text, exported) => {
    const { metric, crate_ceilings: crateCeilings, ceilings } = JSON.parse(text);
    const kept = Object.fromEntries(
      Object.entries(ceilings).filter(([path]) => exported.has(path)),
    );
    return `${JSON.stringify({ metric, crate_ceilings: crateCeilings, ceilings: kept }, null, 2)}\n`;
  },
};
