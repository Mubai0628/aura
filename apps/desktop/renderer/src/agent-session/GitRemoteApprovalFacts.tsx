import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';
import { GIT_RUNS } from './GitApprovalFacts';

export function GitRemoteApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const content = view.operation.content;
  const resource = content.resources.find((item) => item.scope_kind === 'git_remote_destination');
  if (resource?.scope_kind !== 'git_remote_destination')
    return (
      <Fact wide name="远端">
        <span role="alert">远端批准信息缺失，请重新发起操作。</span>
      </Fact>
    );
  const facts = resource.facts;
  const push = content.action_kind === 'git.push';
  return (
    <>
      <Fact wide name="远端">
        {facts.remote} · {facts.target.remote_url}
      </Fact>
      <Fact name="分支">
        {facts.local_branch ?? '分离 HEAD'} →{' '}
        {facts.target.remote_branch || '按远端 fetch 配置读取'}
      </Fact>
      {push ? (
        <Fact name="推送">
          {facts.outgoing_count === null
            ? '没有上次 fetch 的记录，提交数未知'
            : `${facts.outgoing_count} 个提交（按最近一次 fetch 计算）`}
        </Fact>
      ) : null}
      {push && facts.outgoing_subjects.length > 0 ? (
        <Fact wide name="提交">
          <ul>
            {facts.outgoing_subjects.map((subject, index) => (
              <li key={index}>{subject}</li>
            ))}
          </ul>
        </Fact>
      ) : null}
      {facts.force_with_lease ? (
        <Fact wide name="覆盖">
          精确 force-with-lease，期望远端提交 <code>{facts.force_with_lease}</code>
          ；每次单独批准，不能用会话批准
        </Fact>
      ) : push ? (
        <Fact wide name="本会话允许">
          只覆盖这个物理仓库、远端地址和远端分支的普通推送；重启和换权限后仍有效，可在会话联网批准中撤销
        </Fact>
      ) : (
        <Fact name="合并">只做快进；有分歧时请在终端合并或变基</Fact>
      )}
      <Fact name="方式">{GIT_RUNS}</Fact>
      <Fact name="联网">
        Git 自己联网，用本机的 hook、签名、LFS、凭据和网络配置，不走 Aura 的代理
      </Fact>
      <Fact name="断线">远端可能已经收到；先查结果，不自动重发</Fact>
    </>
  );
}
