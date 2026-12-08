import type { SkillSource, SkillState, SkillView } from '@aura/contracts/generated';
import type { StateMark } from '../ui/Mark';

export const skillSourceLabel = (source: SkillSource): string => {
  switch (source) {
    case 'aura_store':
      return '已导入 Aura';
    case 'aura_builtin':
      return 'Aura 自带';
    case 'agent_global':
      return '我的 .agents';
    case 'claude_global':
      return '我的 .claude';
    case 'workspace':
      return '当前工作区';
    case 'claude_workspace':
      return '当前工作区 .claude';
    case 'plugin':
      return '插件';
  }
};

export const skillStateLabel = (skill: SkillView): string => {
  const state: SkillState = skill.state;
  switch (state) {
    case 'ready':
      return skill.missing_references.length ? '可用 · 部分引用的文件缺失' : '可用';
    case 'disabled':
      return '已停用';
    case 'not_trusted':
      return '工作区未信任，模型看不到';
    case 'content_changed':
      return '内容已变化，信任工作区后可用';
    case 'invalid':
      return '无法使用';
    case 'unavailable':
      return '无法读取';
  }
};

/** A Skill's state in its line, when its switch does not say it. */
export const skillMark = (skill: SkillView): StateMark | undefined => {
  const about = skillStateLabel(skill);
  const state: SkillState = skill.state;
  switch (state) {
    case 'ready':
      return skill.missing_references.length
        ? { label: '缺文件', tone: 'warning', about }
        : undefined;
    case 'disabled':
      return undefined;
    case 'not_trusted':
      return { label: '未信任', tone: 'warning', about };
    case 'content_changed':
      return { label: '有变化', tone: 'warning', about };
    case 'invalid':
      return { label: '不能用', tone: 'danger', about };
    case 'unavailable':
      return { label: '读不到', tone: 'danger', about };
  }
};

export const bytesLabel = (bytes: number): string =>
  bytes < 1024
    ? `${bytes} 字节`
    : bytes < 1024 * 1024
      ? `${(bytes / 1024).toFixed(1)} KB`
      : `${(bytes / 1024 / 1024).toFixed(1)} MB`;

export const skillName = (skill: SkillView) => skill.name ?? skill.relative;

/** The plugin a plugin's Skill came with; a plugin's Skill is trusted and removed with it. */
export const skillPlugin = (skill: SkillView) =>
  skill.source === 'plugin' ? (skill.plugin ?? '') : undefined;

export const skillUsable = (skill: SkillView) =>
  skill.state !== 'invalid' && skill.state !== 'unavailable';
