import {
  cloneElement,
  isValidElement,
  useEffect,
  useRef,
  useState,
  type ComponentPropsWithoutRef,
} from 'react';
import type { ExtraProps } from 'streamdown';
import { copyText } from './clipboard';
import { nodeText } from './markdown-text';
import { ToolIcon } from './tool-icon';

const FAILED = '没能复制，请重试';

/** A code block with its copy button. The renderer draws the block itself, marked as one. */
export function Fence({ children, node }: ComponentPropsWithoutRef<'pre'> & ExtraProps) {
  const [said, setSaid] = useState<string>();
  const shown = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(shown.current), []);
  if (!isValidElement<Record<string, unknown>>(children)) return children;
  const copy = async () => {
    const refused = await copyText(nodeText(node).replace(/\n$/u, ''), FAILED);
    setSaid(refused ?? '已复制');
    window.clearTimeout(shown.current);
    shown.current = window.setTimeout(() => setSaid(undefined), 1600);
  };
  return (
    <div className="markdown-fence">
      {cloneElement(children, { 'data-block': 'true' })}
      <button
        aria-label={said ?? '复制代码'}
        className="icon-button"
        onClick={() => void copy()}
        title={said ?? '复制代码'}
        type="button"
      >
        <ToolIcon name={said === '已复制' ? 'check' : said ? 'circle-alert' : 'copy'} size={16} />
      </button>
    </div>
  );
}
