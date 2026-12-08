import type {
  ExecutionApprovalView,
  GitBranchInput,
  GitCommitInput,
} from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';
import { GitRemoteApprovalFacts } from './GitRemoteApprovalFacts';

/** A Git call runs as `git` in a terminal would; Aura does not confine what it writes. */
export const GIT_RUNS = '与在终端运行 git 相同，Aura 不隔离它的文件写入';

export function GitApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const { action, action_kind: tool } = view.operation.content;
  if (['git.sync', 'git.push'].includes(tool)) return <GitRemoteApprovalFacts view={view} />;
  const commit = tool === 'git.commit' ? (action as unknown as GitCommitInput) : undefined;
  const branch = commit ? undefined : (action as unknown as GitBranchInput);
  return (
    <>
      {commit ? (
        <>
          <Fact wide name="说明">
            <pre>{commit.message}</pre>
          </Fact>
          <Fact wide name="文件">
            {commit.staged_only ? (
              '只提交已暂存的内容'
            ) : (
              <ul>
                {(commit.paths ?? []).map((path) => (
                  <li key={path}>{path}</li>
                ))}
              </ul>
            )}
          </Fact>
        </>
      ) : branch ? (
        <>
          <Fact name="操作">
            {branch.kind === 'create'
              ? branch.switch
                ? '新建并切换分支'
                : '新建分支'
              : '切换本地分支'}
          </Fact>
          <Fact name="分支">{branch.name}</Fact>
          {branch.kind === 'create' ? <Fact name="起点">{branch.start ?? '当前 HEAD'}</Fact> : null}
        </>
      ) : null}
      <Fact name="方式">{GIT_RUNS}</Fact>
      <Fact name="保留">本机 Git 的 hook、签名和 LFS；不跳过 hook，不强制丢弃本地改动</Fact>
    </>
  );
}
