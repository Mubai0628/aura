import { ipcRenderer } from 'electron';
import {
  BROWSER_PRIVACY_CHANNEL,
  isPrivacyId,
  webOrigin,
  type PrivacyCommand,
  type PrivacyResult,
} from '../shared/browser-privacy.js';

function record(input: unknown): input is Record<string, unknown> {
  return !!input && typeof input === 'object' && !Array.isArray(input);
}
const origin = (s: unknown): s is string => typeof s === 'string' && webOrigin(s) === s;
const label = (s: unknown): s is string => typeof s === 'string' && s.length <= 360;

function read(input: unknown): PrivacyResult {
  if (!record(input)) throw Error();
  if (input.ok === false && typeof input.message === 'string')
    return { ok: false, message: input.message.slice(0, 400) };
  if (input.ok !== true) throw Error();
  if (input.changed === true) return { ok: true, changed: true };
  const { preview, accounts, blocked, origins, authorization, suggestion } = input;
  if (record(preview)) {
    if (
      !isPrivacyId(preview.id) ||
      (preview.origin !== null && !origin(preview.origin)) ||
      !label(preview.domain) ||
      !Array.isArray(preview.affected) ||
      !preview.affected.every(origin) ||
      typeof preview.tabs !== 'number' ||
      !Number.isSafeInteger(preview.tabs)
    )
      throw Error();
    return {
      ok: true,
      preview: {
        id: preview.id,
        origin: preview.origin,
        domain: preview.domain,
        affected: preview.affected,
        tabs: preview.tabs,
      },
    };
  }
  if (
    !Array.isArray(accounts) ||
    !Array.isArray(blocked) ||
    !blocked.every(origin) ||
    !Array.isArray(origins) ||
    !origins.every(origin)
  )
    throw Error();
  const safe = accounts.map((account: unknown) => {
    if (
      !record(account) ||
      !origin(account.origin) ||
      !isPrivacyId(account.id) ||
      !label(account.label)
    )
      throw Error();
    return { origin: account.origin, id: account.id, label: account.label };
  });
  return {
    ok: true,
    accounts: safe,
    blocked,
    origins,
    ...(input.unavailable === true ? { unavailable: true } : {}),
    ...(isPrivacyId(authorization) ? { authorization } : {}),
    ...(record(suggestion) && label(suggestion.label) && typeof suggestion.update === 'boolean'
      ? { suggestion: { label: suggestion.label, update: suggestion.update } }
      : {}),
  };
}

export async function privacy(input: PrivacyCommand): Promise<PrivacyResult> {
  try {
    return read(await ipcRenderer.invoke(BROWSER_PRIVACY_CHANNEL, input));
  } catch {
    return { ok: false, message: '浏览器没有返回可用的操作结果，请刷新后核对。' };
  }
}
