import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';

interface BoundFile {
  path: string;
  content: string;
  previous: string | null;
}

const actionOf = (view: ExecutionApprovalView): Record<string, unknown> => {
  const action = view.operation.content.action;
  return action && typeof action === 'object' && !Array.isArray(action)
    ? (action as Record<string, unknown>)
    : {};
};

/** The exact files Core bound into the Operation; nothing here is re-rendered. */
function boundFiles(view: ExecutionApprovalView): BoundFile[] {
  const files = actionOf(view).files;
  if (!Array.isArray(files)) return [];
  return files.flatMap((file: unknown) => {
    if (!file || typeof file !== 'object') return [];
    const { path, content, previous } = file as Record<string, unknown>;
    return typeof path === 'string' && typeof content === 'string'
      ? [{ path, content, previous: typeof previous === 'string' ? previous : null }]
      : [];
  });
}

function BoundFileList({ files, label }: { files: BoundFile[]; label: string }) {
  return (
    <ul aria-label={label}>
      {files.map((file) => (
        <li key={file.path}>
          <details>
            <summary>
              {file.previous === null ? '新建' : '替换'} {file.path}
            </summary>
            <pre>{file.content}</pre>
            {file.previous === null ? null : (
              <details>
                <summary>被替换的原内容</summary>
                <pre>{file.previous}</pre>
              </details>
            )}
          </details>
        </li>
      ))}
    </ul>
  );
}

/** `/init`'s one answer: exactly these files with exactly this text. */
export function WorkspaceInitApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  return (
    <>
      <Fact wide name="写入">
        <BoundFileList files={boundFiles(view)} label="初始化写入内容" />
      </Fact>
      <Fact name="方式">全部写入或都不写；文件先被改动时不覆盖</Fact>
    </>
  );
}

/** A workspace command change: the files a save writes, or the folder a removal takes. */
export function CommandApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const action = actionOf(view);
  if (view.operation.content.action_kind === 'commands.delete')
    return (
      <>
        <Fact name="删除">
          {typeof action.folder === 'string' ? `整个文件夹 ${action.folder}` : null}
        </Fact>
        {typeof action.template === 'string' ? (
          <Fact wide name="模板">
            <pre>{action.template}</pre>
          </Fact>
        ) : null}
      </>
    );
  return (
    <>
      <Fact wide name="写入">
        <BoundFileList files={boundFiles(view)} label="命令写入内容" />
      </Fact>
      <Fact name="方式">全部写入或都不写</Fact>
      <Fact name="作用">命令只是发送前可以改的文字，不授予任何权限</Fact>
    </>
  );
}
