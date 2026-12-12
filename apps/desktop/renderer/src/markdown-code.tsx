import { cloneElement, isValidElement, useContext, type ComponentPropsWithoutRef } from 'react';
import type { ExtraProps } from 'streamdown';
import { nodeText } from './markdown-text';
import { CodeCopyButton } from './markdown-copy';
import { HtmlPreviewMode, isHtmlDocument } from './message-media/html-context';
import { OfflineDemo } from './message-media/OfflineDemo';
import { cornerActions } from './message-media/corner-actions';

/** A code block with its copy button. The renderer draws the block itself, marked as one. */
export function Fence({ children, node }: ComponentPropsWithoutRef<'pre'> & ExtraProps) {
  const mode = useContext(HtmlPreviewMode);
  if (!isValidElement<Record<string, unknown>>(children)) return children;
  const code = node?.children[0];
  const classes = code?.type === 'element' ? code.properties['className'] : undefined;
  const names = Array.isArray(classes) ? classes : [];
  if (
    mode !== 'off' &&
    (names.some((name) => /^language-html?$/iu.test(String(name))) ||
      (!names.some((name) => String(name).startsWith('language-')) &&
        isHtmlDocument(nodeText(node))))
  ) {
    const source = nodeText(node).replace(/\n$/u, '');
    return <OfflineDemo key={source} source={source} />;
  }
  return (
    <div className="markdown-fence" {...cornerActions}>
      {cloneElement(children, { 'data-block': 'true' })}
      <CodeCopyButton source={() => nodeText(node).replace(/\n$/u, '')} />
    </div>
  );
}
