import { isPrivacyId, webOrigin, type PrivacyCommand } from '../../../shared/browser-privacy.js';

const identifier = (value: unknown): value is string =>
  typeof value === 'string' && /^[A-Za-z0-9_-]{1,80}$/u.test(value);

export function parsePrivacy(value: unknown): PrivacyCommand | undefined {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return undefined;
  const { kind, sessionId, pageId, origin, id, authorization } = value as Record<string, unknown>;
  const length = Object.keys(value).length;
  if (kind === 'list' && length === 1) return { kind };
  if (length === 2) {
    if ((kind === 'delete' || kind === 'clear') && isPrivacyId(id)) return { kind, id };
    if (kind === 'preview' && origin === null) return { kind, origin };
    if (
      (kind === 'preview' || kind === 'unblock') &&
      typeof origin === 'string' &&
      origin === webOrigin(origin)
    )
      return { kind, origin };
  }
  if (!identifier(sessionId) || !identifier(pageId)) return undefined;
  if (kind === 'inspect' && length === 3) return { kind, sessionId, pageId };
  if (!isPrivacyId(authorization)) return undefined;
  if (kind === 'fill' && length === 5 && isPrivacyId(id))
    return { kind, sessionId, pageId, id, authorization };
  if ((kind === 'save' || kind === 'dismiss' || kind === 'never') && length === 4)
    return { kind, sessionId, pageId, authorization };
  return undefined;
}
