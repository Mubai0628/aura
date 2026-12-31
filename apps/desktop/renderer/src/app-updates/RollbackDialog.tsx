import { useId, useState } from 'react';
import { QuestionDialog } from '../ui/QuestionDialog';

export function RollbackDialog({
  target,
  busy,
  valid,
  needsData,
  error,
  onCancel,
  onConfirm,
}: {
  target: string;
  busy: boolean;
  valid: boolean;
  /** The update changed the data, so going back always puts the copy from before it back. */
  needsData: boolean;
  error: string | undefined;
  onCancel: () => void;
  onConfirm: (restoreData: boolean) => Promise<boolean>;
}) {
  const warningId = useId();
  const [chosen, setRestoreData] = useState(false);
  const restoreData = needsData || chosen;
  return (
    <QuestionDialog
      busy={busy}
      error={valid ? error : '版本状态已变化，请关闭后重新确认。'}
      layer="confirmation"
      ready={valid}
      title="回到上一版本"
      tone="danger"
      yes={restoreData ? '恢复数据并回退' : '确认回退'}
      onNo={onCancel}
      onYes={() => void onConfirm(restoreData)}
    >
      <p>将回到 {target} 并重启 Aura。运行中的任务会被中断，请先保存未保存的内容。</p>
      <label>
        <input
          aria-describedby={restoreData ? warningId : undefined}
          checked={restoreData}
          disabled={busy || needsData}
          onChange={(event) => setRestoreData(event.target.checked)}
          type="checkbox"
        />
        同时恢复更新前的数据
      </label>
      {restoreData ? (
        <p className="is-danger" id={warningId}>
          {needsData
            ? `这次更新升级了数据，${target} 无法完整读取。回退时将恢复更新前的数据库备份。`
            : '将恢复更新到当前版本之前的备份，'}
          更新之后的新会话和改动不会出现在还原的数据库里。工作区文件和网站登录状态不会随数据库回退。
        </p>
      ) : null}
    </QuestionDialog>
  );
}
