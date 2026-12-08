import { useState } from 'react';
import { QuestionDialog } from '../ui/QuestionDialog';
import { branchFrom, type BranchMade } from './branch';
import { userMessage } from './user-message';
import './branch.css';

/**
 * Before a branch is made the user is told what it carries and
 * what it does not. A refusal is shown here and can be tried again; nothing half made is left.
 */
export function BranchDialog({
  sessionId,
  title,
  turnTaskId,
  onBranched,
  onClose,
}: {
  sessionId: string;
  title: string;
  turnTaskId: string;
  onBranched: (made: BranchMade) => void;
  onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const confirm = async () => {
    setBusy(true);
    setError(undefined);
    try {
      onBranched(await branchFrom(sessionId, turnTaskId));
    } catch (reason) {
      setError(userMessage(reason, '没能新建分支，没有留下半个分支，可以重试。'));
      setBusy(false);
    }
  };
  const name = title.trim() || '新会话';
  return (
    <QuestionDialog
      busy={busy}
      error={error}
      title="从这一轮新建分支？"
      yes={error ? '重试' : '新建分支'}
      onNo={onClose}
      onYes={() => void confirm()}
    >
      <ul>
        <li>会新建会话“分支：{name}”，带着开头到这一轮的全部对话</li>
        <li>文件不会分支，两个会话共用工作区里的文件</li>
        <li>单独授权过、已发给模型的内容一起带过去；新读取工作区外的文件、网页仍会先问你</li>
        <li>权限模式相同，不带“本会话允许”的批准；分支从普通模式开始</li>
      </ul>
      {/* While the conversation is copied, the dialog says so and what comes next. */}
      {busy ? (
        <p className="agent-branch-progress" role="status">
          <span aria-hidden="true" className="agent-branch-spinner" />
          正在打开分支：先带上最近的几轮，较早的消息会在分支里继续复制。
        </p>
      ) : null}
    </QuestionDialog>
  );
}
