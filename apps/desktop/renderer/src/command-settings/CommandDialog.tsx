import { useState } from 'react';
import type { CommandEntry } from '@aura/contracts/generated';
import { ToolIcon } from '../tool-icon';
import type { Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';

/** One of the user's commands: what it says to the model, where it is, and removing it. */
export function CommandDialog({
  command,
  busy,
  said,
  onOpenFolder,
  onRemove,
  onClose,
}: {
  command: CommandEntry;
  busy: boolean;
  /** What the last action here came to. */
  said: Notice | undefined;
  onOpenFolder: () => void;
  onRemove: () => void;
  onClose: () => void;
}) {
  const [asking, setAsking] = useState(false);
  return (
    <SmallDialog
      named
      said={said}
      title={`/${command.name}`}
      actions={
        // A plugin's command is in the plugin's folder and goes with it.
        command.source === 'plugin' ? null : (
          <>
            <Stone disabled={busy} label="打开文件夹" side="below" onClick={onOpenFolder}>
              <ToolIcon name="folder-open" size={16} />
            </Stone>
            {command.source === 'user' ? (
              <Stone
                disabled={busy}
                label={`删除 /${command.name}`}
                side="below"
                tip="删除"
                tone="danger"
                onClick={() => setAsking(true)}
              >
                <ToolIcon name="trash" size={16} />
              </Stone>
            ) : null}
          </>
        )
      }
      ask={
        <Ask
          busy={busy}
          question={`删除 /${command.name} 和它的文件夹？不能撤销`}
          yes="删除"
          onNo={() => setAsking(false)}
          onYes={() => {
            setAsking(false);
            onRemove();
          }}
        />
      }
      asking={asking}
      onClose={onClose}
    >
      {command.description ? <p>{command.description}</p> : null}
      {command.issue ? <p role="alert">未提供：{command.issue}</p> : null}
      {command.template == null ? null : (
        <pre aria-label={`/${command.name} 的模板`} className="code-block">
          {command.template}
        </pre>
      )}
      {command.location ? <p className="is-path">{command.location}</p> : null}
    </SmallDialog>
  );
}

const FORMAT = `command.toml
  name = "review"
  title = "审查改动"
  description = "列出本次改动的风险"
  argument_hint = "范围（可选）"
  version = 1
template.md
  请审查 $ARGUMENTS 的改动……`;

/** What a command's folder holds. */
export function CommandFormatDialog({ onClose }: { onClose: () => void }) {
  return (
    <SmallDialog title="命令文件格式" onClose={onClose}>
      <pre className="code-block">{FORMAT}</pre>
      <p>文件夹名就是命令名，用小写字母、数字和 -。</p>
      <p>$ARGUMENTS 是插入后光标所在的位置。声明 runtime 的命令不会提供。</p>
    </SmallDialog>
  );
}
