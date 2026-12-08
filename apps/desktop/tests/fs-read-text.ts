import type { ProviderRequest } from './s06-file-write-provider.mjs';

/**
 * The file text in an `fs.read` result as the model reads it: one line of JSON about the file,
 * then each line after its number and a tab (a characters range follows the header as it is).
 * The lines come back joined by `\n`, without the file's final line break. Undefined for any
 * other result: a failure, a picture, or another tool's answer.
 */
export function fsReadText(content: string): string | undefined {
  const newline = content.indexOf('\n');
  const head = newline === -1 ? content : content.slice(0, newline);
  let fields: unknown;
  try {
    fields = JSON.parse(head);
  } catch {
    return undefined;
  }
  if (fields === null || typeof fields !== 'object' || !('path' in fields)) return undefined;
  const body = newline === -1 ? '' : content.slice(newline + 1);
  if (!('lines' in fields)) return body;
  if (body === '') return '';
  return body
    .split('\n')
    .map((line) => line.replace(/^\d+\t/u, ''))
    .join('\n');
}

/** The file text of the request's latest tool result when it is an `fs.read` of a text file. */
export function lastFsReadText(request: ProviderRequest): string | undefined {
  const message = request.messages
    .filter((value) => (value as { role?: string }).role === 'tool')
    .at(-1) as { content: string } | undefined;
  return message === undefined ? undefined : fsReadText(message.content);
}
