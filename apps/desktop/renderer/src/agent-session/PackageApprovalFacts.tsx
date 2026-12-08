import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';
import type { PackageResource } from './approval-facts';
import { packageDisplayName, usePackageSummaries } from '../tool-packages/package-labels';

/** The one request a package HTTP tool sends, with its query hidden like other web calls. */
function requestLine(action: Record<string, unknown>): string {
  const request = (action.request ?? {}) as { method?: unknown; url?: unknown };
  const method = typeof request.method === 'string' ? request.method : 'GET';
  if (typeof request.url !== 'string') return `${method}（地址未知）`;
  try {
    const url = new URL(request.url);
    return `${method} ${url.origin}${url.pathname}${url.search ? '?（查询参数已隐藏）' : ''}`;
  } catch {
    return `${method} 无效地址`;
  }
}

/**
 * What approving an installed package tool means. A program of a package runs as the user, and
 * the card says so plainly instead of implying an isolation Aura does not provide.
 */
export function PackageApprovalFacts({
  view,
  resource,
}: {
  view: ExecutionApprovalView;
  resource: PackageResource;
}) {
  const packages = usePackageSummaries(true);
  const content = view.operation.content;
  const action = content.action as Record<string, unknown>;
  const network = content.capabilities.includes('ordinary_network');
  // A program's operation is the model's arguments; an HTTP operation wraps them
  // beside the exact request Core built.
  const argumentsShown = resource.runtime === 'http' ? action.arguments : action;
  return (
    <>
      <Fact name="工具包">{packageDisplayName(packages, resource.package_id)}</Fact>
      <Fact name="工具">{content.action_kind}</Fact>
      <Fact name="内容指纹">{resource.package_fingerprint.hex.slice(0, 12)}</Fact>
      {resource.runtime === 'program' ? (
        <>
          <Fact name="停止">结束它的整个进程树</Fact>
          <Fact wide name="身份">
            以你的 Windows 用户身份运行，权限不限于工作区，Aura 不隔离它的文件写入
          </Fact>
          <Fact wide name="联网">
            {network
              ? '由程序自己联网，Aura 不限定它连接的地址，也不隔离私网；程序可以忽略代理设置'
              : '工具包声明不联网；Aura 不在系统层面拦截它联网'}
          </Fact>
          {view.mode === 'read_only' ? (
            <Fact name="只读">每次运行都会询问，不能「本会话允许」</Fact>
          ) : null}
        </>
      ) : (
        <>
          <Fact wide name="请求">
            {requestLine(action)}
          </Fact>
          <Fact name="方式">Aura 代为发出，不跟随重定向，结果按工具声明校验</Fact>
          {content.credentials.length ? (
            <Fact name="凭据">用你为这个工具绑定的凭据，只发往它允许的网站，模型看不到</Fact>
          ) : null}
        </>
      )}
      {view.approval.allowed_decisions.includes('allow_session') ? (
        <Fact wide name="本会话允许">
          只覆盖这个工具包这一版内容的工具，不含内置工具和其他工具包；内容变化后要重新批准，撤销、到期或删除会话时失效
        </Fact>
      ) : null}
      <Fact wide name="参数">
        <pre>{JSON.stringify(argumentsShown ?? null, null, 2)}</pre>
      </Fact>
    </>
  );
}
