import { randomUUID, createHash } from 'node:crypto';
import { open, lstat, mkdir, rename, unlink } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';
import { BROWSER_PARTITION } from './profile.js';

export interface UserProtection {
  binding?: () => Promise<string>;
  isEncryptionAvailable(): boolean;
  encryptStringAsync(text: string): Promise<Buffer>;
  decryptStringAsync(data: Buffer): Promise<{ result: string }>;
}

export type StorageOwner = { dataRoot: string; installation: string };

/** The data mover carries this non-secret identity together with the UI profile.
 * Binding to the current absolute profile path would invalidate every move. */
export function bindBrowserStorage(
  protection: UserProtection,
  owner: StorageOwner,
): UserProtection {
  let identity: Promise<string> | undefined;
  return {
    isEncryptionAvailable: () => protection.isEncryptionAvailable(),
    encryptStringAsync: (value) => protection.encryptStringAsync(value),
    decryptStringAsync: (value) => protection.decryptStringAsync(value),
    binding: () => {
      identity ??= profileBinding(owner).catch((error) => {
        identity = undefined;
        throw error;
      });
      return identity;
    },
  };
}

// Only an absent directory entry means the book is empty. After discovery,
// even ENOENT (for example from the protection service) is a read failure.
async function localBytes(path: string, limit: number): Promise<Buffer | undefined> {
  const entry = await lstat(path, { bigint: true }).catch((error: unknown) => {
    if (absent(error)) return undefined;
    throw error;
  });
  if (!entry) return undefined;
  if (!entry.isFile() || entry.nlink !== 1n || entry.size > BigInt(limit)) {
    throw Error('browser.invalid_local_record');
  }
  const file = await open(path, 'r');
  try {
    const active = await file.stat({ bigint: true });
    if (
      !active.isFile() ||
      active.dev !== entry.dev ||
      active.ino !== entry.ino ||
      active.nlink !== 1n ||
      active.size !== entry.size
    ) {
      throw Error('browser.invalid_local_record');
    }
    // A changed file cannot turn the size check into an unbounded read.
    const bytes = Buffer.alloc(Number(entry.size) + 1);
    let n = 0;
    while (n < bytes.length) {
      const read = await file.read(bytes, n, bytes.length - n, n);
      if (read.bytesRead === 0) break;
      n += read.bytesRead;
    }
    if (n !== Number(entry.size)) throw Error('browser.invalid_local_record');
    return bytes.subarray(0, n);
  } finally {
    await file.close();
  }
}

async function profileBinding(owner: StorageOwner) {
  const path = join(owner.dataRoot, 'browser-profile.v1');
  const existing = await localBytes(path, 36);
  let id: string;
  if (existing) {
    id = existing.toString('utf8');
    if (!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/u.test(id))
      throw Error('browser.invalid_profile');
  } else {
    const file = await open(path, 'wx', 0o600);
    try {
      id = randomUUID();
      await file.writeFile(id);
      await file.sync();
    } finally {
      await file.close();
    }
  }
  return createHash('sha256')
    .update(JSON.stringify([resolve(owner.installation).toLowerCase(), id]))
    .digest('hex');
}

export const absent = (err: unknown) =>
  err instanceof Error && 'code' in err && err.code === 'ENOENT';

export class SerialWork {
  #tail = Promise.resolve();
  run<T>(work: () => Promise<T>): Promise<T> {
    const current = this.#tail.then(work);
    this.#tail = current.then(
      () => undefined,
      () => undefined,
    );
    return current;
  }
  settled(): Promise<void> {
    return this.#tail;
  }
}

/** A versioned encrypted record bound to this installation, partition and use.
 * The name is a constant or a digest, never a supplied path. */
export class LocalRecord {
  readonly #root: string;
  readonly #protection: UserProtection;
  readonly #limit: number;

  constructor(root: string, protection: UserProtection, limit = 2_097_152) {
    this.#root = resolve(root);
    this.#protection = protection;
    this.#limit = limit;
  }

  #validate(name: string) {
    if (!this.#protection.isEncryptionAvailable() || !/^[a-z0-9][a-z0-9.-]{1,90}$/u.test(name))
      throw new Error('browser.local_protection_unavailable');
  }

  async #scope(name: string) {
    const location = this.#protection.binding
      ? [await this.#protection.binding(), basename(this.#root)]
      : this.#root;
    return createHash('sha256')
      .update(JSON.stringify([location, BROWSER_PARTITION, name, 1]))
      .digest('hex');
  }

  async get(name: string): Promise<unknown> {
    this.#validate(name);
    const path = join(this.#root, name);
    try {
      const data = await localBytes(path, this.#limit);
      if (data === undefined) return undefined;
      if (!(await lstat(this.#root)).isDirectory()) throw Error();
      const scope = await this.#scope(name);
      const { result } = await this.#protection.decryptStringAsync(data);
      const value: unknown = JSON.parse(result);
      if (!Array.isArray(value) || value.length !== 2 || value[0] !== scope) throw Error();
      return value[1];
    } catch {
      // Neither parser diagnostics nor decryption failures can cross the IPC boundary.
      throw new Error('browser.invalid_local_record');
    }
  }

  async put(name: string, record: unknown, permitted: () => boolean = () => true): Promise<void> {
    this.#validate(name);
    const scope = await this.#scope(name);
    const text = JSON.stringify([scope, record]);
    if (Buffer.byteLength(text) > this.#limit) throw Error('browser.local_record_limit');
    const bytes = await this.#protection.encryptStringAsync(text);
    if (bytes.byteLength > this.#limit) throw Error('browser.local_record_limit');
    await mkdir(this.#root, { recursive: true, mode: 0o700 });
    if (!(await lstat(this.#root)).isDirectory())
      throw new Error('browser.invalid_local_directory');
    const file = join(this.#root, name);
    const tmp = join(this.#root, randomUUID() + '.saving');
    const handle = await open(tmp, 'wx', 0o600);
    try {
      try {
        await handle.writeFile(bytes);
        await handle.sync();
      } finally {
        await handle.close();
      }
      if (!permitted()) throw Error('browser.change_expired');
      await rename(tmp, file);
    } catch (err) {
      await unlink(tmp).catch(() => undefined);
      throw err;
    }
  }
}
