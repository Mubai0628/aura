/**
 * A workspace web page opens in a page of the
 * user's own. Main finds where the file really is, inside the conversation's workspace, before
 * the page may open it and the other files of that workspace.
 */
import { verifiedFile, type VerifiedFile } from './recovery/local.js';
import type { BrowserCommandResult, BrowserUserCommand } from '../../shared/browser-api.js';
import type { CoreSupervisor } from '../core-supervisor.js';
import { locateWorkspaceFile } from '../open-outside.js';
import type { BrowserPages } from './pages.js';

const WEB_PAGE = /\.(?:html?|xhtml)$/iu;

type OpenFile = Extract<BrowserUserCommand, { kind: 'open-file' }>;

export async function openWorkspacePage(
  pages: Pick<BrowserPages, 'openFile' | 'state'>,
  core: Pick<CoreSupervisor, 'refreshWorkspaceSessionSnapshot'> | undefined,
  command: OpenFile,
  opened?: (file: VerifiedFile) => void,
): Promise<BrowserCommandResult> {
  const { sessionId, pageId } = command;
  if (!WEB_PAGE.test(command.path)) return { ok: false, message: '只能在内置浏览器中打开网页文件' };
  if (core === undefined) return { ok: false, message: 'Aura Core 尚未就绪，请稍后再试' };
  let file: VerifiedFile | undefined;
  try {
    const located = await locateWorkspaceFile(
      { workspace_id: command.workspaceId, session_id: sessionId, path: command.path },
      core,
    );
    if ('refused' in located) return { ok: false, message: located.refused };
    file = await verifiedFile(located);
    if (!file) return { ok: false, message: '只能在内置浏览器中打开网页文件' };
  } catch {
    return { ok: false, message: '没有打开这个文件，请重试。' };
  }
  const refused = pages.openFile(sessionId, pageId, file.url, file.root);
  if (refused === undefined) opened?.(file);
  return refused === undefined
    ? { ok: true, state: pages.state(sessionId, pageId) }
    : { ok: false, message: refused };
}
