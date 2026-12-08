import { Facts } from '../ui/Mark';
import { QuestionDialog } from '../ui/QuestionDialog';
import type { RelocationQuestion } from './useWorkspaceRelocation';

/** Whether the folder the user picked is the same project as the Workspace's old folder. */
export function RelocateQuestionDialog({
  busy,
  error,
  question,
  onCancel,
  onConfirm,
}: {
  busy: boolean;
  error: string | undefined;
  question: RelocationQuestion;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <QuestionDialog
      busy={busy}
      error={error}
      title="这是同一个项目吗？"
      yes="是，切换"
      onNo={onCancel}
      onYes={onConfirm}
    >
      <Facts
        facts={[
          ['原位置', <span key="from">{question.from}</span>],
          ['新位置', <span key="to">{question.to}</span>],
        ]}
      />
    </QuestionDialog>
  );
}
