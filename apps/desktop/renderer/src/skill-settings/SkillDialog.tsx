import { useEffect, useState } from 'react';
import type { SkillPreview, SkillRegistryView, SkillView } from '@aura/contracts/generated';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { Facts } from '../ui/Mark';
import type { Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';
import {
  bytesLabel,
  skillName,
  skillPlugin,
  skillSourceLabel,
  skillStateLabel,
  skillUsable,
} from './skill-labels';

const UNREAD = '没有读到这个 Skill；请刷新后重试。';

type Read = { preview: SkillPreview } | { problem: string };

/** One Skill: what it says, where it is, what it says it needs, and the user's choices. */
export function SkillDialog({
  skill,
  busy,
  workspaceTrusted,
  said,
  onPin,
  onUntrust,
  onRemove,
  onReveal,
  onClose,
}: {
  skill: SkillView;
  busy: boolean;
  workspaceTrusted: boolean;
  said: Notice | undefined;
  onPin: (pinned: boolean) => void;
  onUntrust: () => void;
  onRemove: () => void;
  onReveal: () => void;
  onClose: () => void;
}) {
  const [read, setRead] = useState<Read>();
  const [asking, setAsking] = useState(false);
  const usable = skillUsable(skill);
  const { id, fingerprint } = skill;
  const workspace = skill.workspace_id ?? null;
  useEffect(() => {
    if (!usable) return;
    let live = true;
    const show = (next: Read) => {
      if (live) setRead(next);
    };
    void window.aura.v1.previewSkill({ id, workspace_id: workspace }).then(
      (result) =>
        show(
          result.ok ? { preview: result.value } : { problem: userMessage(result.error, UNREAD) },
        ),
      (reason: unknown) => show({ problem: userMessage(reason, UNREAD) }),
    );
    return () => {
      live = false;
    };
  }, [id, workspace, fingerprint, usable]);
  const preview = read && 'preview' in read ? read.preview : undefined;
  const name = skillName(skill);
  const plugin = skillPlugin(skill);
  // A workspace Skill trusted alone before the workspace was trusted as a whole.
  const trustedAlone =
    Boolean(skill.trusted_fingerprint) &&
    (skill.source === 'workspace' || skill.source === 'claude_workspace') &&
    !workspaceTrusted;
  const imported = skill.source === 'aura_store';
  const removal = imported ? '移除' : '删除';
  return (
    <SmallDialog
      named
      title={name}
      said={said}
      actions={
        <>
          {skill.state === 'ready' || skill.pinned ? (
            <Stone
              aria-pressed={Boolean(skill.pinned)}
              disabled={busy}
              label="固定加载"
              side="below"
              tip={skill.pinned ? '取消固定加载' : '固定加载'}
              onClick={() => onPin(!skill.pinned)}
            >
              <AppIcon name="pin" />
            </Stone>
          ) : null}
          {trustedAlone ? (
            <Stone disabled={busy} label="撤销信任" side="below" onClick={onUntrust}>
              <ToolIcon name="circle-slash" size={16} />
            </Stone>
          ) : null}
          <Stone disabled={busy} label="打开文件夹" side="below" onClick={onReveal}>
            <ToolIcon name="folder-open" size={16} />
          </Stone>
          {skill.source === 'plugin' || skill.source === 'aura_builtin' ? null : (
            <Stone
              disabled={busy}
              label={`${removal} ${name}`}
              side="below"
              tip={removal}
              tone="danger"
              onClick={() => setAsking(true)}
            >
              <ToolIcon name="trash" size={16} />
            </Stone>
          )}
        </>
      }
      ask={
        <Ask
          about={skill.path}
          busy={busy}
          question={
            imported
              ? '移除 Aura 里的这份副本？原文件夹不受影响'
              : skill.source === 'agent_global'
                ? '把文件夹移到回收站？其他使用 .agents 的工具也会看不到它'
                : '把它的文件夹移到回收站？'
          }
          yes={removal}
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
      {skill.description ? <p>{skill.description}</p> : null}
      {read && 'problem' in read ? <p role="alert">{read.problem}</p> : null}
      {skill.problems.length ? <p role="alert">{skill.problems.join('；')}</p> : null}
      {skill.warnings.length ? <p className="is-warning">{skill.warnings.join('；')}</p> : null}
      {skill.missing_references.length ? (
        <p className="is-warning">
          SKILL.md 提到但文件夹里没有：{skill.missing_references.join('、')}
        </p>
      ) : null}
      <Facts
        facts={[
          ['来源', plugin === undefined ? skillSourceLabel(skill.source) : `插件 ${plugin}`],
          ['状态', skillStateLabel(skill)],
          [
            '固定加载',
            skill.pinned && skill.state === 'ready'
              ? skill.pinned_left_out
                ? '超出上限，这次没有固定加载'
                : `约 ${skill.pin_tokens ?? 0} token`
              : undefined,
          ],
          [
            '要用工具',
            skill.allowed_tools.length
              ? `${skill.allowed_tools.join('、')}（只是说明，不会因此允许任何工具）`
              : undefined,
          ],
          ['位置', <code key="path">{skill.path}</code>],
        ]}
      />
      {preview ? (
        <section aria-label={`Skill ${name} 的内容`}>
          <pre className="code-block">{preview.skill_md}</pre>
          <details className="file-list">
            <summary>
              文件 {preview.files.length} · {bytesLabel(skill.bytes)}
            </summary>
            <ul>
              {preview.files.map((file) => (
                <li key={file.path}>
                  <code>{file.path}</code>
                  <span>{bytesLabel(file.bytes)}</span>
                </li>
              ))}
            </ul>
          </details>
        </section>
      ) : null}
    </SmallDialog>
  );
}

/** The folders Skills are read from. */
export function SkillRootsDialog({
  roots,
  onClose,
}: {
  roots: SkillRegistryView['roots'];
  onClose: () => void;
}) {
  return (
    <SmallDialog title="Skill 位置" onClose={onClose}>
      <Items label="Skill 位置">
        {roots.map((root) => (
          <Item
            code
            key={`${root.source}:${root.path}`}
            name={skillSourceLabel(root.source)}
            tags={
              root.exists ? null : (
                <span className="tag" title="不存在或是链接，没有读取">
                  没有
                </span>
              )
            }
            value={root.path}
          />
        ))}
      </Items>
    </SmallDialog>
  );
}
