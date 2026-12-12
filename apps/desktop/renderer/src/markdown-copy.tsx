import { useEffect, useRef, useState } from 'react';
import { copyText } from './clipboard';
import { ToolIcon } from './tool-icon';

export function CodeCopyButton({ source }: { source: () => string }) {
  const [said, setSaid] = useState<string>();
  const shown = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(shown.current), []);
  const copy = async () => {
    const refused = await copyText(source(), '没能复制，请重试');
    setSaid(refused ?? '已复制');
    window.clearTimeout(shown.current);
    shown.current = window.setTimeout(() => setSaid(undefined), 1600);
  };
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={said ?? '复制代码'}
      title={said ?? '复制代码'}
      data-feedback={said ? '' : undefined}
      onClick={() => void copy()}
    >
      <ToolIcon name={said === '已复制' ? 'check' : said ? 'circle-alert' : 'copy'} size={16} />
    </button>
  );
}
