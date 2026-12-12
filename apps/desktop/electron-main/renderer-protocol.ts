import { net, protocol } from 'electron';
import { relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import type { WorkspaceMedia } from './workspace-media.js';
import type { ProviderIconProtocol } from './provider-icon-protocol.js';
import { OfflinePreviews } from './offline-preview.js';

export const previews = new OfflinePreviews();
const PRODUCTION_CSP = [
  "default-src 'self'",
  "script-src 'self'",
  'frame-src aura://preview',
  "style-src 'self'",
  "img-src 'self' data: aura:",
  // A workspace's video and sound, streamed from Aura's own scheme.
  "media-src 'self' aura:",
  "font-src 'self'",
  "connect-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "frame-ancestors 'none'",
  "form-action 'none'",
].join('; ');

export const registerProductionProtocol = (
  rendererRoot: string,
  rendererDevelopmentUrl: string | undefined,
  workspaceMedia: WorkspaceMedia,
  providerIcons: ProviderIconProtocol,
): void => {
  protocol.handle('aura', async (request) => {
    const url = new URL(request.url);
    if (url.hostname === 'preview') return previews.serve(request);
    if (url.hostname !== 'app') return new Response('Not found', { status: 404 });
    const media = await workspaceMedia.serve(request);
    if (media !== undefined) return media;
    const providerIcon = await providerIcons.serve(url.pathname);
    if (providerIcon !== undefined) return providerIcon;
    if (rendererDevelopmentUrl !== undefined) return new Response('Not found', { status: 404 });
    const decodedPath = decodeURIComponent(url.pathname === '/' ? '/index.html' : url.pathname);
    const candidate = resolve(rendererRoot, `.${decodedPath}`);
    const back = relative(rendererRoot, candidate);
    if (back.startsWith('..')) return new Response('Not found', { status: 404 });
    const response = await net.fetch(pathToFileURL(candidate).toString());
    const headers = new Headers(response.headers);
    headers.set('Content-Security-Policy', PRODUCTION_CSP);
    headers.set('Cross-Origin-Opener-Policy', 'same-origin');
    headers.set('X-Content-Type-Options', 'nosniff');
    return new Response(response.body, { headers, status: response.status });
  });
};
