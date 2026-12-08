/** The text inside a parsed node, without importing a tree type the renderer
 *  does not export. Only text nodes and their children are read. */
export function nodeText(node: unknown): string {
  if (node === null || typeof node !== 'object') return '';
  const value = (node as { value?: unknown }).value;
  if (typeof value === 'string') return value;
  const children = (node as { children?: unknown }).children;
  return Array.isArray(children) ? children.map(nodeText).join('') : '';
}
