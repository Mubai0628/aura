import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';
import { NetworkRequestFacts } from './NetworkRequestFacts';

export function NetworkApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const content = view.operation.content;
  const action = content.action as Record<string, unknown>;
  const asks = (view.requested_capabilities ?? content.capabilities).includes('ordinary_network');
  let destination = '本次普通网络请求';
  if (typeof action.url === 'string') {
    try {
      const url = new URL(action.url);
      destination = `${url.origin}${url.pathname}${url.search ? '?（查询参数已隐藏）' : ''}`;
    } catch {
      destination = '无效地址';
    }
  }
  return (
    <>
      <Fact wide name="地址">
        {destination}
      </Fact>
      <Fact wide name="代理">
        {view.network_proxy_notice}
      </Fact>
      {asks ? null : <Fact name="联网">已经批准过，这次只确认文件目标</Fact>}
      {asks && view.approval.allowed_decisions.includes('allow_session') ? (
        <Fact wide name="本会话允许">
          普通网络工具的所有网站；重启和换权限后仍有效，撤销、到期或删除会话时失效
        </Fact>
      ) : null}
      <Fact name="文件">联网批准不含写文件，下载位置仍按文件规则判断</Fact>
      <Fact name="凭据">只发往你在工具凭据里指定的网站</Fact>
      {content.action_kind === 'http.download' ? (
        <Fact name="保存到">
          {typeof action.path === 'string' ? action.path : '见文件目标'} ·{' '}
          {action.overwrite === true ? '可覆盖已有文件' : '只新建，不覆盖'}
        </Fact>
      ) : null}
      <NetworkRequestFacts kind={content.action_kind} action={action} />
    </>
  );
}
