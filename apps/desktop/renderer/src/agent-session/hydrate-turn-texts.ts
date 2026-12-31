import type { AgentMessageTextSource, AgentTurnView } from '@aura/contracts/generated';
import {
  cachedBody,
  pageCacheKey,
  PAGE_CACHE_ENTRY_BYTES,
  queueId,
  utf8Bytes,
  writePageCache,
} from './message-text-cache';

const HYDRATE_PAGE_BYTES = 32_768;

interface HydrateTarget {
  sessionId: string;
  source: AgentMessageTextSource;
  preview: string;
  totalBytes: number;
  sealedRevision: string;
}

function collectTurnTargets(sessionId: string, turns: readonly AgentTurnView[]): HydrateTarget[] {
  const targets: HydrateTarget[] = [];
  for (const turn of turns) {
    for (const msg of turn.user_messages) {
      if (
        msg.sealed_revision &&
        msg.total_bytes > utf8Bytes(msg.text) &&
        msg.total_bytes <= PAGE_CACHE_ENTRY_BYTES
      ) {
        targets.push({
          sessionId,
          source: { kind: 'user', event_id: msg.event_id },
          preview: msg.text,
          totalBytes: msg.total_bytes,
          sealedRevision: msg.sealed_revision,
        });
      }
    }
    if (turn.turn.state.state === 'completed' && !turn.plan) {
      const finalSource = turn.final_text_source;
      const finalStep =
        finalSource?.kind === 'assistant_step'
          ? turn.assistant_messages.find((m) => m.model_step_id === finalSource.model_step_id)
          : undefined;
      if (finalStep) {
        if (
          !finalStep.partial &&
          finalStep.sealed_revision &&
          finalStep.text_total_bytes > utf8Bytes(finalStep.text) &&
          finalStep.text_total_bytes <= PAGE_CACHE_ENTRY_BYTES
        ) {
          targets.push({
            sessionId,
            source: { kind: 'assistant', model_step_id: finalStep.model_step_id },
            preview: finalStep.text,
            totalBytes: finalStep.text_total_bytes,
            sealedRevision: finalStep.sealed_revision,
          });
        }
      } else if (turn.completion?.digest) {
        const preview = turn.completion.preview ?? turn.turn.state.final_report;
        if (
          turn.completion.total_bytes > utf8Bytes(preview) &&
          turn.completion.total_bytes <= PAGE_CACHE_ENTRY_BYTES
        ) {
          targets.push({
            sessionId,
            source: { kind: 'completion', turn_task_id: turn.turn.turn_task_id },
            preview,
            totalBytes: turn.completion.total_bytes,
            sealedRevision: turn.completion.digest,
          });
        }
      }
    }
  }
  return targets;
}

async function fetchSealedBody(
  target: HydrateTarget,
  readText: NonNullable<Window['aura']['v1']['readAgentMessageText']>,
  signal?: AbortSignal,
): Promise<void> {
  const id = queueId(target.sessionId, target.source);
  const key = pageCacheKey(id, target.sealedRevision, target.totalBytes);
  if (cachedBody(key, target.preview, target.totalBytes) !== undefined) return;

  let offset = 0;
  const parts: string[] = [];
  while (offset < target.totalBytes) {
    if (signal?.aborted) return;
    const result = await readText({
      session_id: target.sessionId,
      source: target.source,
      offset,
      limit: HYDRATE_PAGE_BYTES,
    });
    if (signal?.aborted || !result.ok) return;
    const page = result.value;
    if (
      page.body_id != null ||
      page.from_offset !== offset ||
      page.total_bytes !== target.totalBytes ||
      page.sealed_revision !== target.sealedRevision
    ) {
      return;
    }
    const delta = utf8Bytes(page.text);
    if (delta === 0 || offset + delta > target.totalBytes) return;
    parts.push(page.text);
    offset += delta;
  }
  const full = parts.join('');
  if (utf8Bytes(full) === target.totalBytes && full.startsWith(target.preview)) {
    writePageCache(key, full);
  }
}

/**
 * Pre-fetches truncated sealed user messages and completed final answers into the
 * in-memory message text cache before turns mount so history scrolling avoids
 * preview-to-full height jumps and double Markdown parses.
 */
export async function hydrateTurnsText(
  sessionId: string,
  turns: readonly AgentTurnView[],
  options: { concurrency?: number; signal?: AbortSignal } = {},
): Promise<void> {
  if (typeof window === 'undefined') return;
  const readText = window.aura?.v1?.readAgentMessageText;
  if (typeof readText !== 'function') return;
  const targets = collectTurnTargets(sessionId, turns).filter((target) => {
    const key = pageCacheKey(
      queueId(target.sessionId, target.source),
      target.sealedRevision,
      target.totalBytes,
    );
    return cachedBody(key, target.preview, target.totalBytes) === undefined;
  });
  if (targets.length === 0) return;

  const limit = Math.max(1, options.concurrency ?? 4);
  let cursor = 0;
  const worker = async (): Promise<void> => {
    while (cursor < targets.length && !options.signal?.aborted) {
      const target = targets[cursor];
      cursor += 1;
      if (!target) continue;
      try {
        await fetchSealedBody(target, readText, options.signal);
      } catch {
        // MessageText retries independently if a speculative pre-fetch fails.
      }
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, targets.length) }, () => worker()));
}
