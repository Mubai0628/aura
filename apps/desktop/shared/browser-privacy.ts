/** The browser exposes opaque references and masked labels only. */
export const BROWSER_PRIVACY_CHANNEL = 'aura:v1:browser-privacy';
export type BrowserTarget = { sessionId: string; pageId: string };
export type SiteAccount = { id: string; origin: string; label: string };
export interface PrivacyPanel {
  accounts: SiteAccount[];
  blocked: string[];
  origins: string[];
  authorization?: string;
  suggestion?: { label: string; update: boolean };
  unavailable?: boolean;
}
export type CleanupPreview = {
  id: string;
  origin: string | null;
  domain: string;
  affected: string[];
  tabs: number;
};
export type PrivacyCommand =
  | { kind: 'list' }
  | ({ kind: 'inspect' } & BrowserTarget)
  | ({ kind: 'fill'; id: string; authorization: string } & BrowserTarget)
  | ({ kind: 'save' | 'dismiss' | 'never'; authorization: string } & BrowserTarget)
  | { kind: 'delete'; id: string }
  | { kind: 'unblock'; origin: string }
  | { kind: 'preview'; origin: string | null }
  | { kind: 'clear'; id: string };

export type PrivacyResult =
  | ({ ok: true } & PrivacyPanel)
  | { ok: true; preview: CleanupPreview }
  | { ok: true; changed: true }
  | { ok: false; message: string };

export const isPrivacyId = (value: unknown): value is string =>
  typeof value === 'string' &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u.test(value);

export function webOrigin(input: unknown): string | undefined {
  if (typeof input !== 'string' || input.length > 8192) return undefined;
  let parsed: URL;
  try {
    parsed = new URL(input);
  } catch {
    return undefined;
  }
  if (!['http:', 'https:'].includes(parsed.protocol) || parsed.username || parsed.password)
    return undefined;
  return parsed.origin;
}
