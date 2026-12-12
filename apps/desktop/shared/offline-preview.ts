export const PREVIEW_CHANNEL = 'aura:v1:offline-preview';
export const PREVIEW_LIMIT = 512 * 1024;
export type PreviewResult = { ok: true; url: string } | { ok: false; message: string };
export const isPreviewUrl = (url: string) => /^aura:\/\/preview\/[a-f0-9-]{36}$/u.test(url);
