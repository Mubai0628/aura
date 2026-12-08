/** A path as Windows writes it, without the prefix that lifts its length limit. */
export const plainPath = (path: string) =>
  path.replace(/^\\\\\?\\UNC\\/u, String.raw`\\`).replace(/^\\\\\?\\/u, '');
