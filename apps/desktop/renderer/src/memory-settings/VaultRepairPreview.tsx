import type { MemoryDesktopRepairPreview } from '@aura/contracts/generated';
import { VaultFileRow } from './VaultFileRow';

/** What a repair would write, file by file; nothing is written until it is applied. */
export function VaultRepairPreview({
  preview: { changes, manual },
  busy,
  apply,
}: {
  preview: MemoryDesktopRepairPreview;
  busy: boolean;
  apply: () => void;
}) {
  return (
    <>
      {changes.length ? (
        <ul className="memory-changes" aria-label="会修改的文件">
          {changes.map((change) => (
            <VaultFileRow
              key={change.path}
              path={change.path}
              title={change.title}
              note={change.changes.join('；')}
            />
          ))}
        </ul>
      ) : (
        <p>没有能自动修复的文件</p>
      )}
      {manual.length ? (
        <>
          <h3>需要手动处理</h3>
          <ul className="memory-changes">
            {manual.map((file) => (
              <VaultFileRow key={file.path} path={file.path} note={file.reason} />
            ))}
          </ul>
        </>
      ) : null}
      {changes.length ? (
        <div className="memory-actions">
          <button
            type="button"
            className="button is-small memory-repair-apply"
            disabled={busy}
            title="只补结构、缺省字段和关系，不改正文；写入前再核对一次文件"
            onClick={apply}
          >
            应用此预览
          </button>
        </div>
      ) : null}
    </>
  );
}
