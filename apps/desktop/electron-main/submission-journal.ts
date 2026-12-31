import { bindSelections, selectionsUnchanged, type SelectionProofs } from './submission-files.js';
import { createHash } from 'node:crypto';
import { mkdir, open, readFile, unlink, rename, lstat } from 'node:fs/promises';
import { join } from 'node:path';
import type { CommandInvocationId, SessionId } from '@aura/contracts/generated';
import type { AgentMainParams, AgentMainResult } from '../shared/generated/routes.js';
import { isUnconfirmedCommandOutcome, type IpcFailureLike } from '../shared/ipc-request-failure.js';
import { createAuraId, idToBytes } from './ids.js';

type Input = 'agent.start' | 'agent.submit';
type Payload = AgentMainParams[Input];
type Pending = {
  method: Input;
  input: Payload;
  token: string;
  invocation: CommandInvocationId;
  proofs?: SelectionProofs;
};
type Recovery = AgentMainParams['agent.submission.resolve'];
type View = AgentMainResult['agent.submission.resolve'];
type Send = (method: Input, input: Payload, id: CommandInvocationId) => Promise<unknown>;
type Inspect = (session: SessionId, id: CommandInvocationId) => Promise<boolean>;
interface Seal {
  isEncryptionAvailable(): boolean;
  encryptStringAsync(text: string): Promise<Buffer>;
  decryptStringAsync(data: Buffer): Promise<{ result: string }>;
}

const MAX_BYTES = 64 * 1024 * 1024;
function missing(error: unknown) {
  return error instanceof Error && 'code' in error && error.code === 'ENOENT';
}
function settled(error: unknown): boolean {
  if (typeof error !== 'object' || error === null || !('envelope' in error)) return false;
  const envelope = error.envelope as IpcFailureLike | undefined;
  return Boolean(envelope?.code && envelope.terminal && !isUnconfirmedCommandOutcome(envelope));
}
async function needsSelection({ input, proofs }: Pending): Promise<boolean> {
  // An unproved path or a mutable MCP URI does not identify the bytes previously selected.
  return Boolean(
    input.attachments?.some((a) => a.kind === 'mcp_resource') ||
    input.references?.some((r) => r.kind === 'workspace_path') ||
    input.skill_ids?.length ||
    !(await selectionsUnchanged(input.attachments ?? [], proofs)),
  );
}

/** Private to a profile. The renderer can name a displayed entry, never supply its invocation. */
export class SubmissionJournal {
  readonly #busy = new Set<string>();
  readonly #inspections = new Map<SessionId, Promise<View>>();
  #installer: string | undefined;
  readonly #root: string;
  readonly #seal: Seal;
  constructor(
    root: string,
    seal: Seal,
    private readonly wasPicked: (path: string) => boolean = () => false,
  ) {
    this.#root = root;
    this.#seal = seal;
  }

  /** Refuse new submissions without decrypting, resending or erasing any pending message. */
  pauseForInstaller(id: string): boolean {
    if (this.#busy.size || (this.#installer && this.#installer !== id)) return false;
    this.#installer = id;
    return true;
  }

  resumeAfterInstaller(id: string): void {
    if (this.#installer === id) this.#installer = undefined;
  }

  get installerPending(): boolean {
    return this.#installer !== undefined;
  }

  #path(session: SessionId) {
    return join(this.#root, createHash('sha256').update(session).digest('hex') + '.pending');
  }

  async #exclusive<T>(session: SessionId, fn: () => Promise<T>): Promise<T> {
    if (this.#installer || this.#busy.has(session)) throw new Error('agent.submission_busy');
    this.#busy.add(session);
    try {
      return await fn();
    } finally {
      this.#busy.delete(session);
    }
  }

  async #read(session: SessionId): Promise<Pending | undefined> {
    const file = this.#path(session);
    let encrypted: Buffer;
    try {
      const info = await lstat(file);
      if (!info.isFile() || info.isSymbolicLink() || info.nlink !== 1 || info.size > MAX_BYTES)
        throw new Error('agent.submission_corrupt');
      encrypted = await readFile(file);
    } catch (e) {
      if (missing(e)) return undefined;
      throw e;
    }
    try {
      const { result } = await this.#seal.decryptStringAsync(encrypted);
      const pending = JSON.parse(result) as Pending;
      idToBytes('civ', pending.invocation);
      idToBytes('cor', pending.token);
      if (
        pending.input.session_id !== session ||
        !['agent.start', 'agent.submit'].includes(pending.method)
      )
        throw new Error();
      return pending;
    } catch {
      throw new Error('agent.submission_unreadable');
    }
  }

  async #save(pending: Pending) {
    if (!this.#seal.isEncryptionAvailable())
      throw new Error('agent.submission_protection_unavailable');
    const file = this.#path(pending.input.session_id);
    await mkdir(this.#root, { recursive: true, mode: 0o700 });
    const body = JSON.stringify(pending);
    if (Buffer.byteLength(body) > MAX_BYTES) throw new Error('agent.submission_too_large');
    const encrypted = await this.#seal.encryptStringAsync(body);
    if (encrypted.length > MAX_BYTES) throw new Error('agent.submission_too_large');
    const temporary = file + '.saving';
    // A crash before rename left a temporary file, but never sent the command.
    await unlink(temporary).catch((error: unknown) => {
      if (!missing(error)) throw error;
    });
    const handle = await open(temporary, 'wx', 0o600);
    try {
      try {
        await handle.writeFile(encrypted);
        await handle.sync();
      } finally {
        await handle.close();
      }
      await rename(temporary, file);
    } catch (error) {
      await unlink(temporary).catch(() => undefined);
      throw error;
    }
  }

  async #remove(session: SessionId) {
    try {
      await unlink(this.#path(session));
    } catch (error) {
      if (!missing(error)) throw error;
    }
  }

  forget(session: SessionId) {
    return this.#exclusive(session, async () => {
      await this.#remove(session);
      try {
        await unlink(this.#path(session) + '.saving');
      } catch (error) {
        if (!missing(error)) throw error;
      }
    });
  }

  async #deliver(pending: Pending, send: Send) {
    let result: unknown;
    try {
      result = await send(pending.method, pending.input, pending.invocation);
    } catch (error) {
      if (settled(error)) await this.#remove(pending.input.session_id);
      throw error;
    }
    // A failed cleanup cannot turn a successful send into a second submission. A retained
    // entry will be reconciled against Core before any retry.
    await this.#remove(pending.input.session_id).catch(() => undefined);
    return result;
  }

  async submit(method: Input, input: Payload, send: Send): Promise<unknown> {
    // Opening a conversation probes its journal. Only a confirmed empty probe
    // can let a new send proceed. Never queue behind an actual send or retry.
    const opening = this.#inspections.get(input.session_id);
    if (opening && (await opening).state !== 'none') throw new Error('agent.submission_busy');
    return this.#exclusive(input.session_id, async () => {
      const old = await this.#read(input.session_id);
      if (old) throw new Error('agent.submission_pending');
      const picked = input.attachments?.some((item) => item.kind === 'file')
        ? await bindSelections(input.attachments, this.wasPicked)
        : undefined;
      const pending: Pending = {
        method,
        input: picked ? { ...input, attachments: picked.drafts } : input,
        ...(picked && { proofs: picked.proofs }),
        invocation: createAuraId('civ'),
        token: createAuraId('cor'),
      };
      await this.#save(pending);
      return this.#deliver(pending, send);
    });
  }

  resolve(req: Recovery, inspect: Inspect, send: Send): Promise<View> {
    if (req.action !== 'inspect') return this.#resolve(req, inspect, send);
    const session = req.session_id;
    const current = this.#inspections.get(session);
    if (current) return current;
    const opening = this.#resolve(req, inspect, send).finally(() => {
      this.#inspections.delete(session);
    });
    this.#inspections.set(session, opening);
    return opening;
  }

  #resolve(req: Recovery, inspect: Inspect, send: Send): Promise<View> {
    return this.#exclusive<View>(req.session_id, async () => {
      const session = req.session_id;
      const pending = await this.#read(session);
      if (!pending) {
        if (req.action !== 'inspect') throw new Error('agent.submission_stale');
        return { state: 'none' };
      }
      if (req.action !== 'inspect' && req.token !== pending.token)
        throw new Error('agent.submission_stale');
      if (await inspect(session, pending.invocation)) {
        await this.#remove(session);
        return { state: 'accepted', text: pending.input.text };
      }
      if (req.action === 'discard') {
        await this.#remove(session);
        return { state: 'none' };
      }
      const reselect = await needsSelection(pending);
      if (req.action === 'retry') {
        if (reselect) throw new Error('agent.submission_reselect');
        await this.#deliver(pending, send);
        return { state: 'accepted' };
      }
      return {
        state: reselect ? 'reselect' : 'unaccepted',
        token: pending.token,
        text: pending.input.text,
        attachment_count: pending.input.attachments?.length ?? 0,
      };
    });
  }
}
