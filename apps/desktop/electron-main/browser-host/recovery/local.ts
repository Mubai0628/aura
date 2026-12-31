import { createHash } from 'node:crypto';
import { stat } from 'node:fs/promises';
import { sep } from 'node:path';
import { pathToFileURL } from 'node:url';
import type { CoreSupervisor } from '../../core-supervisor.js';
import { rememberablePath } from './address.js';
import { locateWorkspaceFile } from '../../open-outside.js';

export type CurrentCore = () => Pick<CoreSupervisor, 'refreshWorkspaceSessionSnapshot'> | undefined;

export interface VerifiedFile {
  url: string;
  root: string;
  fingerprint: string;
}

// Use the same path, opened target and metadata for both navigation and its recovery
// record. A second lookup here could accidentally bind the page to a replacement file.
export async function verifiedFile(location: {
  root: string;
  target: string;
}): Promise<VerifiedFile | undefined> {
  if (!/[.](?:html?|xhtml)$/iu.test(location.target)) return;
  const meta = await stat(location.target, { bigint: true });
  if (!meta.isFile()) return;
  const fingerprint = createHash('sha256')
    .update(
      [
        location.root,
        location.target,
        meta.dev,
        meta.ino,
        meta.birthtimeNs,
        meta.mtimeNs,
        meta.size,
      ].join('\0'),
    )
    .digest('hex');
  const root = location.root.endsWith(sep) ? location.root : location.root + sep;
  return { fingerprint, url: pathToFileURL(location.target).href, root: pathToFileURL(root).href };
}

export async function localPage(
  core: CurrentCore,
  sessionId: string,
  workspaceId: string,
  path: string,
) {
  const host = core();
  if (!host || !rememberablePath(path)) return;
  const location = await locateWorkspaceFile(
    { session_id: sessionId, workspace_id: workspaceId, path },
    host,
  );
  if ('refused' in location) return;
  return verifiedFile(location);
}
