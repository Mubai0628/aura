import { useEffect, useState } from 'react';
import type { McpServerDetail, McpServerView } from '@aura/contracts/generated';
import { userMessage } from '../agent-session/user-message';
import { Item, Items } from '../ui/Items';
import { GroupName } from '../ui/SettingsPage';

const UNREAD = '服务器的工具没有读到，请刷新后重试。';

/** One server's tools, the tools left out and the end of its error output. */
export function McpServerPanel({ server, refresh }: { server: McpServerView; refresh: number }) {
  const [detail, setDetail] = useState<McpServerDetail>();
  const [error, setError] = useState<string>();
  const { id } = server.config;
  const { state } = server;
  useEffect(() => {
    let live = true;
    void window.aura.v1.describeMcpServer({ id }).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setDetail(result.value);
          setError(undefined);
        } else setError(userMessage(result.error, UNREAD));
      },
      (reason: unknown) => {
        if (live) setError(userMessage(reason, UNREAD));
      },
    );
    return () => {
      live = false;
    };
  }, [id, refresh, state]);
  if (error)
    return (
      <p className="field-validation-error" role="alert">
        {error}
      </p>
    );
  if (!detail || (!detail.tools.length && !detail.skipped_tools.length && !detail.stderr.length))
    return null;
  return (
    <section aria-label={`${server.config.display_name} 的工具`}>
      {detail.tools.length ? (
        <>
          <GroupName count={detail.tools.length} name="工具" />
          <Items>
            {detail.tools.map((tool) => (
              <Item
                key={tool.canonical_name}
                about={tool.title ?? undefined}
                name={<code>{tool.canonical_name}</code>}
                value={tool.description ?? tool.title ?? ''}
              />
            ))}
          </Items>
        </>
      ) : null}
      {detail.skipped_tools.length ? (
        <details className="file-list">
          <summary>没有加入的工具 {detail.skipped_tools.length}</summary>
          <ul>
            {detail.skipped_tools.map((reason) => (
              <li key={reason}>{reason}</li>
            ))}
          </ul>
        </details>
      ) : null}
      {detail.stderr.length ? (
        <details className="file-list" open={state === 'failed'}>
          <summary>
            {server.config.transport.type === 'stdio' ? '错误输出' : '日志与错误'}{' '}
            {detail.stderr.length} 行
          </summary>
          <pre className="code-block">{detail.stderr.join('\n')}</pre>
        </details>
      ) : null}
    </section>
  );
}
