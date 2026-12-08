import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { WorktreeChanges } from '../agent-team/WorktreeChanges';
import { ProgramIcon } from '../composer-references/ProgramIcon';
import { PERMISSION_MODE_NAMES } from '../security/permission-mode-names';
import { commandText, type ApprovalAbout } from './approval-about';
import { Fact } from './ApprovalFact';
import { externalCapabilities } from './approval-facts';
import { BrowserApprovalFacts } from './BrowserApprovalFacts';
import { chromeWarning } from './chrome-approval-facts';
import { DeletionTargets } from './DeletionTargets';
import { OutsideTargets } from './OutsideTargets';

/**
 * What has to be seen before an answer is given, never behind 详情: what cannot be undone, what
 * lies outside the workspace, the program, the credentials, a worktree's changes.
 */
export function ApprovalNotes({
  view,
  about,
  sessionId,
  delegated,
}: {
  view: ExecutionApprovalView;
  about: ApprovalAbout;
  sessionId: string;
  /** A sub-agent asks, so the permission mode shown is its own. */
  delegated: boolean;
}) {
  const { computer, external, secrets, worktree } = about;
  const chrome = about.chrome ? chromeWarning(about.chrome) : null;
  return (
    <div className="approval-notes">
      {about.deletes ? (
        <>
          <p role="alert">这次操作会永久删除文件，不进回收站，无法恢复；只能允许这一次。</p>
          <DeletionTargets action={about.action} actionKind={about.tool} />
        </>
      ) : null}
      {about.outside ? (
        <>
          <p role="alert">这条命令会写工作区以外的位置；只能允许这一次。</p>
          <OutsideTargets text={commandText(about)} />
        </>
      ) : null}
      {chrome ? <p role="alert">{chrome}</p> : null}
      {worktree ? <WorktreeChanges agent={worktree.agent} sessionId={sessionId} /> : null}
      <dl className="approval-facts">
        {computer ? (
          <Fact name="程序">
            <strong className="agent-approval-program" title={computer.appId}>
              <ProgramIcon appId={computer.appId} size={16} />
              {computer.name}
            </strong>
          </Fact>
        ) : null}
        {external.length ? (
          <>
            <Fact wide name="工作区外">
              <ul>
                {external.map((target) => (
                  <li data-scope={target.kind} key={`${target.kind}:${target.display}`}>
                    <code>{target.display}</code> {target.scope}
                  </li>
                ))}
              </ul>
            </Fact>
            <Fact name="能力">{externalCapabilities(view).join('、') || '未声明外部能力'}</Fact>
          </>
        ) : null}
        <BrowserApprovalFacts view={view} />
        {delegated || external.length ? (
          <Fact name="权限">{PERMISSION_MODE_NAMES[view.mode]}</Fact>
        ) : null}
        <Fact name="密钥变量">{secrets.join('、')}</Fact>
      </dl>
    </div>
  );
}
