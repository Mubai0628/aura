import { useEffect, useRef, useState } from 'react';
import type { SkillRegistryView, SkillView, WorkspaceId } from '@aura/contracts/generated';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { formatBytes } from '../files/file-reads';
import { Item } from '../ui/Items';
import { ListArea } from '../ui/ListArea';
import { Mark } from '../ui/Mark';
import { PagedList } from '../ui/PagedList';
import { PageAlert, SettingsPage, type Notice } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { ToolIcon } from '../tool-icon';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { SkillDialog, SkillRootsDialog } from './SkillDialog';
import { skillMark, skillName, skillPlugin, skillSourceLabel, skillUsable } from './skill-labels';

const NO_SKILLS: readonly SkillView[] = [];

type SkillChange = 'enable' | 'disable' | 'untrust' | 'remove';

/** 设置 → Skill: the Skills Aura found, and the user's choices about each. */
export function SkillSettings({
  coreReady,
  workspaceId,
}: {
  coreReady: boolean;
  workspaceId?: WorkspaceId | undefined;
}) {
  const [registry, setRegistry] = useState<SkillRegistryView>();
  const [loadError, setLoadError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string>();
  const busyRef = useRef(false);
  const [notice, setNotice] = useState<Notice>();
  const [roots, setRoots] = useState(false);
  const [opened, setOpened] = useState<string>();
  const workspace = workspaceId ?? null;
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    void window.aura.v1.listSkills({ workspace_id: workspace }).then(
      (result) => {
        if (!live) return;
        if (result.ok) {
          setRegistry(result.value);
          setLoadError(undefined);
        } else setLoadError(userMessage(result.error, 'Skill 列表读取失败，请重试。'));
      },
      (reason: unknown) => {
        if (live) setLoadError(userMessage(reason, 'Skill 列表读取失败，请重试。'));
      },
    );
    return () => {
      live = false;
    };
  }, [coreReady, reload, workspace]);

  async function run(label: string, work: () => Promise<Notice | undefined>) {
    if (busyRef.current || busy) return;
    busyRef.current = true;
    setBusy(label);
    setNotice(undefined);
    try {
      const outcome = await work();
      if (outcome) setNotice(outcome);
      if (outcome?.alert) setReload((value) => value + 1);
    } catch (reason) {
      setNotice({ alert: true, text: userMessage(reason, '操作结果未确认，请刷新后核对。') });
      setReload((value) => value + 1);
    } finally {
      busyRef.current = false;
      setBusy(undefined);
    }
  }
  const applied = (result: ResultEnvelope<SkillRegistryView>, done: string): Notice => {
    if (!result.ok)
      return { alert: true, text: userMessage(result.error, 'Skill 设置没有改变；请刷新后重试。') };
    setRegistry(result.value);
    return { alert: false, text: done };
  };
  const revision = registry?.revision ?? 0;
  const skills = registry?.skills ?? NO_SKILLS;
  // A Skill that leaves the list, removed here or no longer found, takes its dialog with it.
  const shown = opened === undefined ? undefined : skills.find((skill) => skill.id === opened);
  const close = () => setOpened(undefined);
  // A dialog shows what is done in it, never the outcome of an earlier action on another item.
  const openItem = (id: string) => {
    setNotice(undefined);
    setOpened(id);
  };
  const request = (skill: SkillView) => ({
    id: skill.id,
    workspace_id: skill.workspace_id ?? null,
    expected_revision: revision,
  });

  // The listed workspace's two Skill folders are trusted, or no longer trusted, as a whole.
  const trustWorkspace = (trusted: boolean) =>
    run('workspace', async () => {
      if (!workspace) return undefined;
      const scope = { workspace_id: workspace, expected_revision: revision };
      return trusted
        ? applied(await window.aura.v1.trustWorkspaceSkills(scope), '已信任当前工作区的 Skill')
        : applied(await window.aura.v1.untrustWorkspaceSkills(scope), '已撤销对当前工作区的信任');
    });
  const pin = (skill: SkillView, pinned: boolean) =>
    run(`pin:${skill.id}`, async () =>
      applied(
        await window.aura.v1.setSkillPinned({ ...request(skill), pinned }),
        pinned ? `已固定加载 ${skillName(skill)}` : `已取消固定加载 ${skillName(skill)}`,
      ),
    );
  const change = (skill: SkillView, action: SkillChange) =>
    run(`${action}:${skill.id}`, async () => {
      const api = window.aura.v1;
      switch (action) {
        case 'enable':
        case 'disable':
          return applied(
            await api.setSkillEnabled({ ...request(skill), enabled: action === 'enable' }),
            action === 'enable' ? `已启用 ${skillName(skill)}` : `已停用 ${skillName(skill)}`,
          );
        case 'untrust':
          return applied(
            await api.untrustSkill(request(skill)),
            `已撤销对 ${skillName(skill)} 的信任`,
          );
        case 'remove': {
          const done = applied(
            await api.removeSkill(request(skill)),
            skill.source === 'aura_store'
              ? `已移除 ${skillName(skill)}`
              : `已删除 ${skillName(skill)}`,
          );
          // A Skill imported again later under the same id does not reopen this dialog.
          if (!done.alert) close();
          return done;
        }
      }
    });
  // Main opens the folder Core lists for this Skill; the page never sends a path.
  const reveal = (skill: SkillView) =>
    run(`folder:${skill.id}`, async () => {
      const result = await window.aura.v1.openSkillDirectory({
        id: skill.id,
        workspace_id: skill.workspace_id ?? null,
      });
      if (!result.ok)
        return { alert: true, text: userMessage(result.error, '没有打开文件夹；请刷新后重试。') };
      return { alert: !result.value.completed, text: result.value.message };
    });
  // Main shows the dialog; Core copies a folder or unpacks a ZIP file and checks it.
  const importFrom = (kind: 'folder' | 'archive') =>
    run('import', async () => {
      const chosen =
        kind === 'folder'
          ? await window.aura.v1.selectSkillDirectory({})
          : await window.aura.v1.selectSkillArchive({});
      if (!chosen.ok)
        return { alert: true, text: userMessage(chosen.error, '没有打开选择窗口；请重试。') };
      if (!chosen.value.path) return undefined;
      return applied(
        await window.aura.v1.importSkill({ path: chosen.value.path, expected_revision: revision }),
        '已导入，可以使用',
      );
    });

  const locked = busy !== undefined;
  const row = (skill: SkillView) => {
    const name = skillName(skill);
    const plugin = skillPlugin(skill);
    return (
      <Item
        key={skill.id}
        state={skill.state}
        lead={
          <ToggleSwitch
            checked={skill.enabled && skillUsable(skill)}
            disabled={locked || !skillUsable(skill)}
            label={`启用 ${name}`}
            onCheckedChange={(on) => void change(skill, on ? 'enable' : 'disable')}
          />
        }
        name={name}
        value={skill.description || ''}
        facts={[
          ['文件', skill.file_count],
          ['大小', formatBytes(skill.bytes)],
          ['许可', skill.license],
        ]}
        tags={
          <>
            {skill.pinned && skill.state === 'ready' ? (
              <Mark
                mark={
                  skill.pinned_left_out
                    ? { label: '没固定上', tone: 'warning', about: '超出上限，这次没有固定加载' }
                    : { label: '固定', about: `固定加载 约 ${skill.pin_tokens ?? 0} token` }
                }
              />
            ) : null}
            <Mark mark={skillMark(skill)} />
            <span className="tag">
              {plugin === undefined ? skillSourceLabel(skill.source) : `插件 ${plugin}`}
            </span>
          </>
        }
        actions={
          <Stone label={`配置 ${name}`} tip="配置" onClick={() => openItem(skill.id)}>
            <AppIcon name="settings" />
          </Stone>
        }
      >
        {skill.problems.length ? <p role="alert">{skill.problems.join('；')}</p> : null}
      </Item>
    );
  };
  const importStone = (kind: 'folder' | 'archive') => (
    <Stone
      disabled={!coreReady || locked}
      label={kind === 'folder' ? '导入文件夹' : '导入 ZIP'}
      tone={kind === 'folder' ? 'ink' : undefined}
      onClick={() => void importFrom(kind)}
    >
      <AppIcon name={kind === 'folder' ? 'plus' : 'import'} />
    </Stone>
  );
  const trusted = registry?.workspace_trusted === true;
  return (
    <SettingsPage
      title="Skill"
      said={shown ? undefined : notice}
      actions={
        <>
          {workspace && registry ? (
            <Stone
              aria-pressed={trusted}
              disabled={!coreReady || locked}
              label="信任当前工作区的 Skill"
              tip={trusted ? '撤销对当前工作区的信任' : '信任当前工作区的 Skill'}
              onClick={() => void trustWorkspace(!trusted)}
            >
              <AppIcon name="shield" />
            </Stone>
          ) : null}
          {registry ? (
            <Stone label="Skill 位置" onClick={() => setRoots(true)}>
              <ToolIcon name="folder-open" size={16} />
            </Stone>
          ) : null}
          {importStone('archive')}
          <Stone label="刷新" onClick={() => setReload((value) => value + 1)}>
            <AppIcon name="refresh" />
          </Stone>
          {importStone('folder')}
        </>
      }
    >
      {registry?.issue ? <PageAlert>{registry.issue}</PageAlert> : null}
      {registry && skills.some((skill) => skill.pinned) ? (
        <p className="page-note">
          {`固定加载 约 ${registry.pinned_tokens ?? 0} / ${registry.pinned_limit ?? 0} token`}
        </p>
      ) : null}
      <ListArea
        icon="book"
        coreReady={coreReady}
        empty={skills.length === 0}
        error={loadError}
        noun=" Skill"
        read={registry !== undefined}
        onRetry={() => setReload((value) => value + 1)}
      >
        <PagedList className="items" items={skills} label="Skill" row={row} />
      </ListArea>
      {shown ? (
        <SkillDialog
          key={shown.id}
          busy={locked}
          said={notice}
          skill={shown}
          workspaceTrusted={trusted}
          onClose={close}
          onPin={(pinned) => void pin(shown, pinned)}
          onRemove={() => void change(shown, 'remove')}
          onReveal={() => void reveal(shown)}
          onUntrust={() => void change(shown, 'untrust')}
        />
      ) : null}
      {roots && registry ? (
        <SkillRootsDialog roots={registry.roots} onClose={() => setRoots(false)} />
      ) : null}
    </SettingsPage>
  );
}
