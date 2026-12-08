import { useEffect, useState } from 'react';
import type { ExecutionApprovalView, McpTransport } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';
import type { McpServerResource } from './approval-facts';

/** The trusted configuration of the asking server, when the registry still has it unchanged. */
function useTrustedTransport(server: McpServerResource): McpTransport | undefined {
  const [transport, setTransport] = useState<McpTransport>();
  const { server_id: id, config_fingerprint: fingerprint } = server;
  useEffect(() => {
    let live = true;
    Promise.resolve()
      .then(() => window.aura.v1.listMcpServers({}))
      .then((result) => {
        if (!live || !result.ok) return;
        const trusted = result.value.servers.find(
          (view) => view.config.id === id && view.fingerprint === fingerprint.hex,
        );
        setTransport(trusted?.config.transport);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [id, fingerprint.hex]);
  return transport;
}

/**
 * What approving an MCP tool call means. Aura does not judge what a server's tool does, so the
 * card says how the server runs and what each answer covers instead of implying a check.
 */
export function McpApprovalFacts({
  view,
  server,
}: {
  view: ExecutionApprovalView;
  server: McpServerResource;
}) {
  const content = view.operation.content;
  const transport = useTrustedTransport(server);
  return (
    <>
      <Fact name="服务器">{server.server_id}</Fact>
      <Fact name="工具">{content.action_kind}</Fact>
      <Fact name="配置指纹">{server.config_fingerprint.hex.slice(0, 12)}</Fact>
      <Fact name="检查">Aura 不判断这个工具会做什么</Fact>
      <Fact wide name="运行">
        {transport?.type === 'http' ? (
          <>
            调用参数经 Aura 的网络网关发到 <code>{transport.url}</code>
            ，不跟随跳转，由那里的服务器处理
          </>
        ) : transport?.type === 'stdio' ? (
          '本机服务器以你的身份运行，能读写你的文件、访问网络'
        ) : (
          '本机服务器以你的身份运行，能读写你的文件、访问网络；HTTP 服务器会收到这次调用的参数'
        )}
      </Fact>
      <Fact name="结果">作为外部内容交给模型，不当作指令</Fact>
      <Fact wide name="参数">
        <pre>{JSON.stringify(content.action, null, 2)}</pre>
      </Fact>
    </>
  );
}
