import { QuestionDialog } from '../ui/QuestionDialog';

export function RestartUpdateDialog({
  version,
  busy,
  valid,
  error,
  onCancel,
  onConfirm,
}: {
  version: string;
  busy: boolean;
  valid: boolean;
  error: string | undefined;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <QuestionDialog
      busy={busy}
      error={valid ? error : '版本状态已变化，请关闭后重新确认。'}
      layer="confirmation"
      ready={valid}
      title="重启并更新"
      tone="danger"
      yes="重启并更新"
      onNo={onCancel}
      onYes={onConfirm}
    >
      <p>将更新到 {version} 并重启 Aura。运行中的任务会被中断，请先保存未保存的内容。</p>
    </QuestionDialog>
  );
}
