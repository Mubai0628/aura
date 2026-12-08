import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { commandText, type ApprovalAbout } from './approval-about';
import { Fact } from './ApprovalFact';

export function ShellApprovalFacts({
  view,
  about,
}: {
  view: ExecutionApprovalView;
  about: ApprovalAbout;
}) {
  const asks = (capability: string) => about.requested.includes(capability);
  const subject = about.tool.startsWith('terminal.') ? 'Agent 终端' : 'Shell';
  return (
    <>
      <Fact wide name="命令">
        {commandText(about) ? <pre>{commandText(about)}</pre> : null}
      </Fact>
      <Fact wide name="请求">
        {[
          asks('process_execute') ? `运行 ${subject}` : '',
          asks('ordinary_network') ? `${subject} 联网` : '',
          asks('download_artifact') ? '下载' : '',
        ]
          .filter(Boolean)
          .join('、')}
        ；三种批准分别记录，可单独撤销
      </Fact>
      <Fact wide name="身份">
        以你的 Windows 用户权限运行，不受系统级只读或目录限制；脚本和程序内部做什么看不到
      </Fact>
      <Fact wide name="联网">
        代理只通过环境变量提供，未强制，程序可以忽略；只读模式下声明联网要单独批准，其他模式不问
      </Fact>
      <Fact wide name="再问">
        完全访问以外，下载、安装依赖和拉取代码每个会话问一次，删除文件或写到工作区以外每次都问
      </Fact>
      {/* Only where it can be chosen. */}
      {view.approval.allowed_decisions.includes('allow_session') ? (
        <Fact wide name="本会话允许">
          {asks('download_artifact') && !asks('process_execute')
            ? '本会话之后的下载命令'
            : '本会话的普通命令，运行批准不含联网'}
          ，PowerShell、CMD 与 Agent
          终端都算；重启和换权限后仍有效，撤销、到期或删除会话时失效；其他会话、插件和 MCP 不能用
        </Fact>
      ) : null}
    </>
  );
}
