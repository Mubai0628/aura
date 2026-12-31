import type { MessageReferenceView } from '@aura/contracts/generated';
import type { SendingAttachmentPreview } from '../composer-attachments/attachment-files';

/** How long a message travels from the composer to its place in the conversation. */
export const WAY_MS = 520;
/** How long a queued message hops from the composer into the queue card above it. */
export const QUEUE_WAY_MS = 420;
/** How long an unused flight origin stays eligible before expiring. */
const ORIGIN_TTL_MS = 5_000;

export interface SendOrigin {
  x: number;
  y: number;
  /** True when measured from a composer block above the textarea (attachments, quotes, chips). */
  fromBlock?: boolean | undefined;
}

export interface ComposerBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface MessageFlight {
  readonly id: number;
  readonly from: SendOrigin;
  readonly composerBox?: ComposerBox | undefined;
}

export interface ActiveTurnFlight {
  kind: 'turn';
  id: number;
  sessionId: string;
  text: string;
  files: string[];
  attachments?: readonly SendingAttachmentPreview[] | undefined;
  references?: readonly MessageReferenceView[] | undefined;
  skills?: ReadonlyArray<{ name: string }> | undefined;
  from: SendOrigin;
  composerBox?: ComposerBox | undefined;
  afterTurnId: string | undefined;
  startedAt: number;
}

export interface ActiveAdditionFlight {
  kind: 'addition';
  id: number;
  sessionId: string;
  additionId: string;
  text: string;
  files: string[];
  attachments?: readonly SendingAttachmentPreview[] | undefined;
  references?: readonly MessageReferenceView[] | undefined;
  from: SendOrigin;
  composerBox?: ComposerBox | undefined;
  startedAt: number;
}

export type ActiveFlight = ActiveTurnFlight | ActiveAdditionFlight;

interface StoredOrigin {
  from: SendOrigin;
  composerBox?: ComposerBox | undefined;
  at: number;
}

let nextFlightId = 1;
const playedFlightIds = new Set<number>();
const queueOrigins = new Map<string, StoredOrigin>();
const additionOrigins = new Map<string, StoredOrigin>();
const pendingAdditionOrigins = new Map<string, StoredOrigin>();
const activeFlights = new Map<string, ActiveFlight>();
const flightListeners = new Set<() => void>();

const notifyFlights = () => flightListeners.forEach((listener) => listener());

const additionKey = (sessionId: string, messageId: string) => `${sessionId}\0${messageId}`;

const isFresh = (entry: StoredOrigin | undefined, now: number): entry is StoredOrigin =>
  entry !== undefined && now - entry.at <= ORIGIN_TTL_MS;

export function createMessageFlight(from: SendOrigin, composerBox?: ComposerBox): MessageFlight {
  const id = nextFlightId;
  nextFlightId += 1;
  return composerBox ? { id, from, composerBox } : { id, from };
}

export function isFlightPlayed(id: number): boolean {
  return playedFlightIds.has(id);
}

export function markFlightPlayed(id: number): void {
  playedFlightIds.add(id);
}

export function subscribeActiveFlight(listener: () => void): () => void {
  flightListeners.add(listener);
  return () => flightListeners.delete(listener);
}

export function getActiveFlight(sessionId: string | undefined): ActiveFlight | undefined {
  return sessionId ? activeFlights.get(sessionId) : undefined;
}

export function hasActiveFlight(sessionId: string | undefined): boolean {
  return sessionId !== undefined && activeFlights.has(sessionId);
}

export function setActiveFlight(flight: ActiveFlight): void {
  activeFlights.set(flight.sessionId, flight);
  notifyFlights();
}

export function clearActiveFlight(sessionId: string, id?: number): void {
  const current = activeFlights.get(sessionId);
  if (!current || (id !== undefined && current.id !== id)) return;
  activeFlights.delete(sessionId);
  notifyFlights();
}

/** Measures the visible bounding box of the composer textarea for collapsed long-message flights. */
export function measureComposerBox(
  field: HTMLTextAreaElement | null | undefined,
): ComposerBox | undefined {
  if (!field || !field.isConnected) return undefined;
  const box = field.getBoundingClientRect();
  if (box.width <= 0 || box.height <= 0) return undefined;
  return { left: box.left, top: box.top, width: box.width, height: box.height };
}

function measureBlockOrigin(
  composer: HTMLElement | null | undefined,
  selector: string,
): SendOrigin | undefined {
  if (!composer || !composer.isConnected) return undefined;
  const target = composer.querySelector<HTMLElement>(selector);
  if (!target || !target.isConnected) return undefined;
  const box = target.getBoundingClientRect();
  if (box.width <= 0 && box.height <= 0) return undefined;
  return { x: box.left, y: box.top, fromBlock: true };
}

/** Measures the top-left of the attachment strip inside the composer. */
export function measureAttachmentOrigin(
  composer: HTMLElement | null | undefined,
): SendOrigin | undefined {
  if (!composer || !composer.isConnected) return undefined;
  const strip = composer.querySelector<HTMLElement>('.composer-attachments');
  const target = strip && strip.isConnected ? strip : composer;
  const box = target.getBoundingClientRect();
  if (box.width <= 0 && box.height <= 0) return undefined;
  return { x: box.left, y: box.top, fromBlock: true };
}

/** Measures the top-left of the typed text inside the composer textarea. */
export function measureSendOrigin(
  field: HTMLTextAreaElement | null | undefined,
): SendOrigin | undefined {
  if (!field || !field.isConnected) return undefined;
  const box = field.getBoundingClientRect();
  const style = getComputedStyle(field);
  return {
    x: box.left + (parseFloat(style.paddingLeft) || 0),
    y: box.top + (parseFloat(style.paddingTop) || 0) - field.scrollTop,
  };
}

/**
 * Measures the launch origin matching the topmost visible content block of the outgoing message
 * (attachments, captured chips, quotes, typed text, reference chips, or skill chips).
 */
export function measureComposerOrigin(
  composer: HTMLElement | null | undefined,
  textarea: HTMLTextAreaElement | null | undefined,
  options?: {
    hasAttachments?: boolean;
    hasCapturedAttachments?: boolean;
    hasQuotes?: boolean;
    hasText?: boolean;
    hasReferences?: boolean;
  },
): SendOrigin | undefined {
  if (options?.hasAttachments) {
    return measureBlockOrigin(composer, '.composer-attachments') ?? measureSendOrigin(textarea);
  }
  if (options?.hasCapturedAttachments) {
    return measureBlockOrigin(composer, '.composer-reference-chips') ?? measureSendOrigin(textarea);
  }
  if (options?.hasQuotes) {
    return measureBlockOrigin(composer, '.composer-quotes') ?? measureSendOrigin(textarea);
  }
  if (options?.hasText) {
    return measureSendOrigin(textarea);
  }
  if (options?.hasReferences) {
    return measureBlockOrigin(composer, '.composer-reference-chips') ?? measureSendOrigin(textarea);
  }
  return (
    measureBlockOrigin(composer, '.composer-attachments') ??
    measureBlockOrigin(composer, '.composer-quotes') ??
    measureSendOrigin(textarea) ??
    measureBlockOrigin(composer, '.composer-reference-chips') ??
    measureBlockOrigin(composer, '.composer-skill-chips')
  );
}

function sampleBezier(p1: number, p2: number, u: number): number {
  const inv = 1 - u;
  return 3 * inv * inv * u * p1 + 3 * inv * u * u * p2 + u * u * u;
}

function sampleBezierDerivative(p1: number, p2: number, u: number): number {
  const inv = 1 - u;
  return 3 * inv * inv * p1 + 6 * inv * u * (p2 - p1) + 3 * u * u * (1 - p2);
}

/** Exact CSS cubic-bezier solver using Newton-Raphson with binary-search fallback. */
export function cubicBezier(x1: number, y1: number, x2: number, y2: number): (t: number) => number {
  return (t: number) => {
    if (t <= 0) return 0;
    if (t >= 1) return 1;
    let u = t;
    for (let i = 0; i < 6; i += 1) {
      const error = sampleBezier(x1, x2, u) - t;
      if (Math.abs(error) < 1e-6) return sampleBezier(y1, y2, u);
      const slope = sampleBezierDerivative(x1, x2, u);
      if (Math.abs(slope) < 1e-6) break;
      const next = u - error / slope;
      if (next < 0 || next > 1) break;
      u = next;
    }
    let low = 0;
    let high = 1;
    u = t;
    for (let i = 0; i < 12; i += 1) {
      const error = sampleBezier(x1, x2, u) - t;
      if (Math.abs(error) < 1e-6) break;
      if (error < 0) low = u;
      else high = u;
      u = (low + high) / 2;
    }
    return sampleBezier(y1, y2, u);
  };
}

export const FLIGHT_EASE_X = cubicBezier(0.38, 0.12, 0.2, 1);
export const FLIGHT_EASE_Y = cubicBezier(0.44, 0.06, 0.18, 1);

export function recordQueueFlight(sessionId: string, from: SendOrigin): void {
  queueOrigins.set(sessionId, { from, at: performance.now() });
}

export function consumeQueueFlight(sessionId: string): SendOrigin | undefined {
  const entry = queueOrigins.get(sessionId);
  queueOrigins.delete(sessionId);
  return isFresh(entry, performance.now()) ? entry.from : undefined;
}

export function clearQueueFlight(sessionId: string): void {
  queueOrigins.delete(sessionId);
}

export function recordAdditionFlight(
  sessionId: string,
  messageId: string,
  from: SendOrigin,
  composerBox?: ComposerBox,
): void {
  additionOrigins.set(
    additionKey(sessionId, messageId),
    composerBox ? { from, composerBox, at: performance.now() } : { from, at: performance.now() },
  );
}

export function consumeAdditionFlight(
  sessionId: string,
  messageId: string,
): { from: SendOrigin; composerBox?: ComposerBox | undefined } | undefined {
  const key = additionKey(sessionId, messageId);
  const entry = additionOrigins.get(key);
  additionOrigins.delete(key);
  if (!isFresh(entry, performance.now())) return undefined;
  return entry.composerBox
    ? { from: entry.from, composerBox: entry.composerBox }
    : { from: entry.from };
}

export function recordPendingAdditionFlight(
  sessionId: string,
  from: SendOrigin,
  composerBox?: ComposerBox,
): void {
  pendingAdditionOrigins.set(
    sessionId,
    composerBox ? { from, composerBox, at: performance.now() } : { from, at: performance.now() },
  );
}

export function consumePendingAdditionFlight(
  sessionId: string,
): { from: SendOrigin; composerBox?: ComposerBox | undefined } | undefined {
  const entry = pendingAdditionOrigins.get(sessionId);
  pendingAdditionOrigins.delete(sessionId);
  if (!isFresh(entry, performance.now())) return undefined;
  return entry.composerBox
    ? { from: entry.from, composerBox: entry.composerBox }
    : { from: entry.from };
}

export function clearPendingAdditionFlight(sessionId: string): void {
  pendingAdditionOrigins.delete(sessionId);
}

export function resetMessageFlightsForTests(): void {
  nextFlightId = 1;
  playedFlightIds.clear();
  queueOrigins.clear();
  additionOrigins.clear();
  pendingAdditionOrigins.clear();
  activeFlights.clear();
  notifyFlights();
}
