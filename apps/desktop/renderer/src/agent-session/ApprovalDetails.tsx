import type { ExecutionApprovalView } from '@aura/contracts/generated';
import type { ApprovalAbout } from './approval-about';
import { shellNames } from './approval-covers';
import { Fact } from './ApprovalFact';
import { ApprovalTechnicalFacts } from './ApprovalTechnicalFacts';
import { ChromeApprovalFacts } from './ChromeApprovalFacts';
import { GitApprovalFacts } from './GitApprovalFacts';
import { McpApprovalFacts } from './McpApprovalFacts';
import { MemoryApprovalFacts } from './MemoryApprovalFacts';
import { NetworkApprovalFacts } from './NetworkApprovalFacts';
import { PackageApprovalFacts } from './PackageApprovalFacts';
import { ShellApprovalFacts } from './ShellApprovalFacts';
import { CommandApprovalFacts, WorkspaceInitApprovalFacts } from './WorkspaceInitApprovalFacts';

/** What the call does and on what, by the kind of call it is. */
function Call({ view, about }: { view: ExecutionApprovalView; about: ApprovalAbout }) {
  if (about.memory) return <MemoryApprovalFacts view={view} />;
  if (about.init) return <WorkspaceInitApprovalFacts view={view} />;
  if (about.command) return <CommandApprovalFacts view={view} />;
  if (about.git) return <GitApprovalFacts view={view} />;
  if (about.shell) return <ShellApprovalFacts about={about} view={view} />;
  if (about.installed) return <PackageApprovalFacts resource={about.installed} view={view} />;
  if (about.mcp) return <McpApprovalFacts server={about.mcp} view={view} />;
  if (about.chrome)
    return (
      <ChromeApprovalFacts
        facts={about.chrome}
        turn={view.approval.allowed_decisions.includes('allow_for_current_turn')}
      />
    );
  if (about.computer || about.runs !== 'native') return null;
  return (
    <Fact wide name="身份">
      以你的 Windows 用户身份运行，权限不限于工作目录，也不受工作区文件范围限制
    </Fact>
  );
}

/** The facts behind 详情: the call, its targets, what a session answer covers and how it runs. */
export function ApprovalDetails({
  view,
  about,
}: {
  view: ExecutionApprovalView;
  about: ApprovalAbout;
}) {
  // Only where it can be chosen.
  const session = view.approval.allowed_decisions.includes('allow_session');
  const consent = view.native_session_consent;
  const own =
    about.memory || about.init || about.command || about.git || about.installed || about.mcp;
  return (
    <dl aria-label="审批详情" className="approval-facts">
      <Call about={about} view={view} />
      {about.shell || about.git || about.mcp || about.installed ? (
        <Fact wide name="回退">
          {about.shell || about.git ? '命令' : '外部工具'}
          产生的修改无法用会话检查点回退，请先核对影响范围。
        </Fact>
      ) : about.files &&
        (view.requested_capabilities ?? view.operation.content.capabilities).some(
          (capability) => !capability.endsWith('_read') && capability.includes('_file_'),
        ) ? (
        <Fact wide name="回退">
          仅能回退 Git 工作树内有完整记录的文本改动。敏感、过大或无法核验的文件不会保留副本。
        </Fact>
      ) : null}
      {about.runs === 'restricted' ? (
        <Fact wide name="身份">
          在受限账户中运行，文件范围限定为工作区，网络与凭据按受限策略处理
        </Fact>
      ) : null}
      {about.workspace.length ? (
        <Fact wide name="目标">
          <ul>
            {about.workspace.map((target) => (
              <li key={target.display}>
                {target.scope ? `${target.display}（${target.scope}）` : target.display}
              </li>
            ))}
          </ul>
        </Fact>
      ) : null}
      {about.network && !own ? <NetworkApprovalFacts view={view} /> : null}
      {about.init || about.command ? (
        <Fact wide name="范围">
          只含列出的这一次改动，不会成为以后的写入授权
        </Fact>
      ) : session && about.files ? (
        <Fact wide name="本会话允许">
          列出的文件或目录，写入含新建、覆盖、删除和改名；重启和换权限后仍有效，撤销、到期或删除会话时失效；被其他程序替换后要重新批准，在
          Aura 编辑器里保存不影响；不含联网
        </Fact>
      ) : session && consent && !own && !about.shell ? (
        <Fact wide name="本会话允许">
          本次 Core 运行中这个会话的普通 {shellNames(consent.shells)}{' '}
          命令；撤销、换权限或重启后失效；其他会话、插件和 MCP 不能用；不表示系统级的工作区隔离
        </Fact>
      ) : null}
      <ApprovalTechnicalFacts view={view} />
    </dl>
  );
}
