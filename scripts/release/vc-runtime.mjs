import { execFileSync } from 'node:child_process';
import { copyFile, mkdir } from 'node:fs/promises';
import { join } from 'node:path';

export const EMBEDDING_CRT = [
  'vcruntime140.dll',
  'vcruntime140_1.dll',
  'msvcp140.dll',
  'msvcp140_1.dll',
].map((path) => ({
  id: 'aura-memory-crt-' + path.slice(0, -4),
  kind: 'chromium',
  path,
  from: 'vcRuntime',
}));

const locate = `
$ErrorActionPreference = 'Stop'
$minimum = [version]'14.44'
$files = @(${EMBEDDING_CRT.map(({ path }) => "'" + path + "'").join(', ')})
$vswhere = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
foreach ($install in (& $vswhere -products '*' -property installationPath)) {
  $redist = Join-Path $install 'VC/Redist/MSVC'
  if (!(Test-Path -LiteralPath $redist -PathType Container)) { continue }
  $available = Get-ChildItem -LiteralPath $redist -Directory |
    Where-Object { $_.Name -match '^14[.][0-9]+[.][0-9]+$' } |
    Sort-Object { [version]($_.Name) } -Descending
  foreach ($candidate in $available) {
    $root = Join-Path $candidate.FullName 'x64/Microsoft.VC143.CRT'
    $versions = @(
      foreach ($name in $files) {
        $path = Join-Path $root $name
        if (Test-Path -LiteralPath $path -PathType Leaf) {
          $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
          [version]::new($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart)
        }
      }
    )
    if ($versions.Count -eq $files.Count -and
        $versions[0] -ge $minimum -and
        @($versions | Select-Object -Unique).Count -eq 1) {
      @{root=$root;version=$versions[0].ToString()} | ConvertTo-Json -Compress
      exit 0
    }
  }
}
throw 'Install the x64 Visual Studio VC143 CRT redistributable files at version 14.44 or newer.'
`;

export function findEmbeddingCrt() {
  return JSON.parse(
    execFileSync('pwsh', ['-NoProfile', '-NonInteractive', '-Command', locate], {
      encoding: 'utf8',
      windowsHide: true,
      stdio: ['ignore', 'pipe', 'inherit'],
    }),
  );
}

/** Bind the copies the worker will actually preload, beside the executable. */
export async function stageEmbeddingCrt(directory, sha256File) {
  const { root, version } = findEmbeddingCrt();
  await mkdir(directory, { recursive: true });
  return await Promise.all(
    EMBEDDING_CRT.map(async (component) => {
      const from = join(root, component.path);
      const to = join(directory, component.path);
      const hash = await sha256File(from);
      const existing = await sha256File(to).catch((error) => {
        if (error.code !== 'ENOENT') throw error;
        return null;
      });
      if (existing !== hash) await copyFile(from, to);
      if ((await sha256File(to)) !== hash) throw new Error(`CRT copy changed: ${to}`);
      return { component, version, hash };
    }),
  );
}
