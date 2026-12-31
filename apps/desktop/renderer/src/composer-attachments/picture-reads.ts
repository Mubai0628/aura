/** Data URLs kept, by their length. A picture is a few hundred KiB, so this holds a long conversation's. */
const BUDGET = 48 * 1024 * 1024;
const RECENT_SENT_MAX = 32;
const RECENT_SENT_TTL_MS = 30_000;

/** Least recently shown first: a hit moves its picture to the end. */
const kept = new Map<string, string>();
const reading = new Map<string, Promise<string | null | undefined>>();
const recentSent = new Map<string, { url: string; at: number }>();
let keptLength = 0;

function recentKey(sessionId: string, name: string): string {
  return `${sessionId}\0${name}`;
}

/** Remembers a locally encoded image right before sending so the landed bubble renders frame 0 without flashing. */
export function rememberSentPicture(sessionId: string, name: string, url: string): void {
  if (!sessionId || !name || !url) return;
  const now = Date.now();
  for (const [key, entry] of recentSent) {
    if (now - entry.at > RECENT_SENT_TTL_MS) recentSent.delete(key);
  }
  const key = recentKey(sessionId, name);
  recentSent.delete(key);
  recentSent.set(key, { url, at: now });
  while (recentSent.size > RECENT_SENT_MAX) {
    const oldest = recentSent.keys().next().value;
    if (oldest === undefined) break;
    recentSent.delete(oldest);
  }
}

export function cachedPicture(
  sessionId: string,
  artifactId: string,
  fallbackName?: string,
): string | undefined {
  const exact = kept.get(`${sessionId}/${artifactId}`);
  if (exact !== undefined) return exact;
  if (!fallbackName) return undefined;
  const key = recentKey(sessionId, fallbackName);
  const entry = recentSent.get(key);
  if (!entry) return undefined;
  if (Date.now() - entry.at > RECENT_SENT_TTL_MS) {
    recentSent.delete(key);
    return undefined;
  }
  return entry.url;
}

/**
 * A picture of a conversation's own record as a data URL: `null` when Core cannot give it, and
 * `undefined` without the bridge. An artifact is one fixed content, so a picture read once is
 * kept and shown again without reading it again; one that failed is asked for again next time.
 */
export function readPicture(
  sessionId: string,
  artifactId: string,
): Promise<string | null | undefined> {
  const key = `${sessionId}/${artifactId}`;
  const hit = kept.get(key);
  if (hit !== undefined) {
    kept.delete(key);
    kept.set(key, hit);
    return Promise.resolve(hit);
  }
  let pending = reading.get(key);
  if (pending === undefined) {
    pending = readOnce(key, sessionId, artifactId).finally(() => reading.delete(key));
    reading.set(key, pending);
  }
  return pending;
}

async function readOnce(key: string, sessionId: string, artifactId: string) {
  const result = await window.aura.v1.browser
    ?.readScreenshot({ session_id: sessionId, artifact_id: artifactId })
    .catch(() => null);
  if (result === undefined) return undefined;
  if (result === null || !result.ok) return null;
  const url = `data:${result.value.media_type};base64,${result.value.data_base64}`;
  keep(key, url);
  return url;
}

function keep(key: string, url: string) {
  if (kept.has(key) || url.length > BUDGET) return;
  kept.set(key, url);
  keptLength += url.length;
  for (const [oldest, old] of kept) {
    if (keptLength <= BUDGET) break;
    kept.delete(oldest);
    keptLength -= old.length;
  }
}

export function resetPictureReadsForTests(): void {
  kept.clear();
  reading.clear();
  recentSent.clear();
  keptLength = 0;
}
