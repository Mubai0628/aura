import { createHash } from 'node:crypto';
import { lstat, open, realpath } from 'node:fs/promises';
import type { BigIntStats } from 'node:fs';
import { isAbsolute, normalize } from 'node:path';
import type { AgentAttachmentDraft } from '@aura/contracts/generated';

// This is a path reference. Keep its exact byte version, never turn it into an
// inline upload. Very large, indirect and unproved paths require a new selection.
const LIMIT = 4 * 1024 * 1024;
const stamp = (info: BigIntStats) =>
  createHash('sha256')
    .update([info.dev, info.ino, info.birthtimeNs, info.ctimeNs, info.mtimeNs, info.size].join('/'))
    .digest('hex');
const normalized = (path: string) =>
  process.platform === 'win32' ? normalize(path).toLowerCase() : normalize(path);

async function version(path: string, budget: number, expected?: string) {
  if (
    !isAbsolute(path) ||
    /^[\\/]{2}/u.test(path) ||
    (process.platform === 'win32' && (!/^[a-z]:[\\/]/iu.test(path) || path.slice(2).includes(':')))
  )
    return;
  const info = await lstat(path, { bigint: true });
  if (
    !info.isFile() ||
    info.isSymbolicLink() ||
    info.nlink !== 1n ||
    !info.ino ||
    info.size > BigInt(budget) ||
    normalized(await realpath(path)) !== normalized(path)
  )
    return;
  const id = stamp(info);
  if (expected && expected !== id) return;
  const file = await open(path, 'r');
  try {
    if (stamp(await file.stat({ bigint: true })) !== id) return;
    // Do not readFile() a growing source. Its final size and version must still agree.
    const bytes = Buffer.alloc(Number(info.size));
    let offset = 0;
    while (offset < bytes.length) {
      const { bytesRead } = await file.read(bytes, offset, bytes.length - offset, offset);
      if (bytesRead === 0) return;
      offset += bytesRead;
    }
    if (
      stamp(await file.stat({ bigint: true })) !== id ||
      stamp(await lstat(path, { bigint: true })) !== id
    )
      return;
    return {
      id,
      bytes: bytes.length,
      hash: { algorithm: 'sha256' as const, hex: createHash('sha256').update(bytes).digest('hex') },
    };
  } finally {
    await file.close();
  }
}

export type SelectionProofs = Record<number, string>;

export async function bindSelections(
  attachments: readonly AgentAttachmentDraft[],
  wasPicked: (path: string) => boolean,
) {
  const drafts = [...attachments];
  const proofs: SelectionProofs = {};
  let remaining = LIMIT;
  for (const [index, draft] of drafts.entries()) {
    if (draft.kind !== 'file' || !wasPicked(draft.path)) continue;
    const saved = await version(draft.path, remaining).catch(() => undefined);
    if (!saved) continue;
    remaining -= saved.bytes;
    proofs[index] = saved.id;
    drafts[index] = { ...draft, expected_hash: saved.hash };
  }
  return { drafts, proofs };
}

export async function selectionsUnchanged(
  drafts: readonly AgentAttachmentDraft[],
  proofs?: SelectionProofs,
) {
  let remaining = LIMIT;
  for (const [index, draft] of drafts.entries()) {
    if (draft.kind !== 'file') continue;
    const id = proofs?.[index];
    if (!id || draft.expected_hash?.algorithm !== 'sha256') return false;
    const now = await version(draft.path, remaining, id).catch(() => undefined);
    if (!now || now.hash.hex !== draft.expected_hash.hex) return false;
    remaining -= now.bytes;
  }
  return true;
}
