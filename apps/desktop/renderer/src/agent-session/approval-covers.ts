import type { ApprovalDecisionKind, ExecutionApprovalView } from '@aura/contracts/generated';
import type { ApprovalAbout } from './approval-about';

const ANSWERS: Record<ApprovalDecisionKind, string> = {
  allow_once: '仅此一次',
  allow_session: '本会话允许',
  allow_for_current_turn: '本轮允许',
  allow_workspace: '本工作区允许',
  deny: '拒绝',
};

export const answerName = (decision: ApprovalDecisionKind, about: ApprovalAbout) =>
  about.chrome && decision === 'allow_session' ? '本会话允许此站点' : ANSWERS[decision];

export const ALWAYS_COVERS = '记进设置里的名单，以后的会话也不再问';

/**
 * The Shells one session answer covers, in the words the card uses. Read from the proposal: the
 * range is a fact about the answer, not about the tool that happened to be approved first.
 */
export function shellNames(shells: readonly ('cmd' | 'powershell')[]): string {
  const ordered = (['powershell', 'cmd'] as const).filter((shell) => shells.includes(shell));
  return (ordered.length ? ordered : ['powershell'])
    .map((shell) => (shell === 'cmd' ? 'CMD' : 'PowerShell'))
    .join(' 与 ');
}

/** What 本会话允许 covers, on one line; the details say the rest. */
function sessionCovers(view: ExecutionApprovalView, about: ApprovalAbout): string {
  const asks = (capability: string) => about.requested.includes(capability);
  if (about.computer) return '本会话里读取和操作这个程序，停止操控后再问';
  if (about.chrome) return '本会话不再为这个网站询问，敏感操作除外';
  if (about.memory) return '本会话写这个记忆库，不含普通文件';
  if (about.installed) return '这个工具包这一版的工具，内容变了再问';
  if (about.tool === 'git.push') return '推到这个仓库的这个远端分支，其他的再问';
  if (about.shell) {
    const asked = [
      asks('process_execute') ? '运行命令' : '',
      asks('ordinary_network') ? '联网' : '',
      asks('download_artifact') ? '下载' : '',
    ].filter(Boolean);
    return `本会话${asked.join('、')}，含 Agent 终端${
      asks('ordinary_network') ? '' : '，不含联网'
    }`;
  }
  const all = [...about.workspace, ...about.external].length > 1 ? '它们' : '它';
  const files = about.requested.some((capability) =>
    /^(workspace|external)_file_(write|create|delete|move)$/u.test(capability),
  )
    ? `可新建、覆盖、删除、改名${all}`
    : `可读取${all}`;
  if (about.network && asks('ordinary_network'))
    return about.files ? `所有网站的联网；${files}` : '所有网站的联网，会话删除时失效';
  if (about.files) return `${files}，会话删除时失效`;
  return view.native_session_consent
    ? `普通 ${shellNames(view.native_session_consent.shells)} 命令，换权限或重启后再问`
    : '本会话里的这一类操作';
}

/** What an answer covers, on the line beside the answers while the pointer or keyboard is on it. */
export function answerCovers(
  decision: ApprovalDecisionKind,
  view: ExecutionApprovalView,
  about: ApprovalAbout,
): string {
  const offered = view.approval.allowed_decisions;
  switch (decision) {
    case 'allow_once':
      return offered.some((other) => other !== 'allow_once' && other !== 'deny')
        ? '只放行这一次'
        : '只放行这一次，下次还会问';
    case 'allow_session':
      return sessionCovers(view, about);
    case 'allow_for_current_turn':
      return about.chrome
        ? '本轮里的读取和操作，敏感操作仍会问'
        : '本轮里这个服务器的调用都放行，下一轮再问';
    case 'allow_workspace':
      return '同样的范围，本工作区的会话都适用';
    case 'deny':
      return about.mcp && offered.includes('allow_for_current_turn')
        ? '本轮里这个服务器的调用都拒绝，不再问'
        : '不执行，模型会知道你拒绝了';
  }
}
