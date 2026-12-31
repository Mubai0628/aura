import { useState } from 'react';
import type { MemorySettingsSnapshot } from '@aura/contracts/generated';
import { Segmented } from '../ui/Segmented';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { useUiSettings } from '../ui-settings-store';
import type { LiveSettings } from './useLiveSettings';

/** The switches of the memory page; each takes effect as it is changed. */
export function GeneralSettings({
  snapshot,
  live: { settings, set, setNative },
}: {
  snapshot: MemorySettingsSnapshot;
  live: LiveSettings;
}) {
  const window = useUiSettings();
  const [issue, setIssue] = useState<string>();
  const native = settings.native_association ?? {};
  const disabled = snapshot.revision == null;
  return (
    <>
      {snapshot.issue ? <p role="alert">{snapshot.issue}</p> : null}
      <SwitchRow
        name="辅助召回"
        hint="发送时自动找出相关的记忆"
        checked={settings.assist_recall ?? false}
        disabled={disabled}
        onChange={(assist_recall) => set({ assist_recall })}
      />
      <SwitchRow
        name="自动带上全局记忆"
        hint="在项目会话里也召回全局记忆"
        checked={settings.global_auto_recall ?? false}
        disabled={disabled}
        onChange={(global_auto_recall) => set({ global_auto_recall })}
      />
      <SwitchRow
        name="自动整理"
        hint="在对话结尾自动让模型总结记忆"
        checked={settings.auto_organize ?? true}
        disabled={disabled}
        onChange={(auto_organize) => set({ auto_organize })}
      />
      <SwitchRow
        name="载入动画"
        hint="进入和切换画布时逐步点亮"
        checked={window.settings.memory_entrance ?? true}
        disabled={window.snapshot?.revision == null || window.saving}
        onChange={(memory_entrance) =>
          void window.save({ ...window.settings, memory_entrance }).then(setIssue)
        }
      />
      {issue ? <p role="alert">{issue}</p> : null}
      <h4 className="setting-rule">关联</h4>
      <SwitchRow
        name="按普通少见词连线"
        hint="人名、团队名也能连线，连错可隐藏"
        checked={native.ordinary_rare_words ?? true}
        disabled={disabled}
        onChange={(ordinary_rare_words) => setNative({ ordinary_rare_words })}
      />
      <SwitchRow
        name="自动标签"
        hint="按向量把相近的记忆分组并起名"
        checked={native.auto_tags ?? false}
        disabled={disabled}
        onChange={(auto_tags) => setNative({ auto_tags })}
      />
      <SwitchRow
        name="搜索结果附带相关笔记"
        checked={native.search_related ?? true}
        disabled={disabled}
        onChange={(search_related) => setNative({ search_related })}
      />
      <SwitchRow
        name="自动召回时带出相关笔记"
        checked={native.associated_recall ?? false}
        disabled={disabled}
        onChange={(associated_recall) => setNative({ associated_recall })}
      />
      <SwitchRow
        name="内容权重参与召回排序"
        hint="归档来源、改变了的说法排在后面"
        checked={native.weighted_recall ?? false}
        disabled={disabled}
        onChange={(weighted_recall) => setNative({ weighted_recall })}
      />
      <ValueRow name="遇到相似笔记">
        <Segmented
          label="遇到相似笔记"
          disabled={disabled}
          options={[
            ['block_create', '模型决定'],
            ['annotate_write', '照常写入'],
          ]}
          value={native.similar_memory_policy ?? 'block_create'}
          onChange={(similar_memory_policy) => setNative({ similar_memory_policy })}
        />
      </ValueRow>
      <ValueRow name="跨库连线写在">
        <Segmented
          label="跨库连线写在"
          disabled={disabled}
          options={[
            ['project', '项目笔记'],
            ['global', '全局笔记'],
          ]}
          value={native.cross_vault_link_owner ?? 'project'}
          onChange={(cross_vault_link_owner) => setNative({ cross_vault_link_owner })}
        />
      </ValueRow>
    </>
  );
}
