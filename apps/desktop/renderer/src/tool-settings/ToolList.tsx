import { useState } from 'react';
import type { AgentToolSettingsView } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { useSettingsDisplayPreferences } from '../settings-display-preferences';
import { HintName } from '../ui/HintName';
import { SwitchRow } from '../ui/SettingRow';
import { Empty, GroupName } from '../ui/SettingsPage';
import { familyName, familyOf, toolUse } from './tool-words';

type Tool = AgentToolSettingsView['tools'][number];

/** Every tool on one line, under its family, with a switch for loading it in every session. */
export function ToolList({
  tools,
  fixed,
  disabled,
  onToggle,
}: {
  tools: readonly Tool[];
  fixed: readonly string[];
  disabled: boolean;
  onToggle: (toolId: string, on: boolean) => void;
}) {
  const [{ toolFamily }, saveDisplay] = useSettingsDisplayPreferences();
  const [words, setWords] = useState('');
  const looked = words.trim().toLowerCase();
  const families = new Map<string, Tool[]>();
  for (const tool of tools) {
    const use = toolUse(tool.name, tool.description);
    if (looked && !`${tool.name} ${use} ${tool.description}`.toLowerCase().includes(looked))
      continue;
    const family = familyOf(tool.name);
    families.set(family, [...(families.get(family) ?? []), tool]);
  }
  const chosen = families.has(toolFamily) ? toolFamily : 'all';
  const count = [...families.values()].reduce((sum, list) => sum + list.length, 0);
  return (
    <section aria-label="会话工具">
      <GroupName name="会话工具" count={count}>
        <label className="pick-search tool-search">
          <AppIcon name="search" size={14} />
          <input
            aria-label="搜索工具"
            placeholder="名称或用途"
            type="search"
            value={words}
            onChange={(event) => setWords(event.target.value)}
          />
        </label>
      </GroupName>
      {families.size > 1 ? (
        <div aria-label="按类别显示" className="chips" role="group">
          {['all', ...families.keys()].map((family) => (
            <button
              key={family}
              aria-pressed={chosen === family}
              className="chip"
              type="button"
              onClick={() => saveDisplay({ toolFamily: family })}
            >
              {family === 'all' ? '全部' : familyName(family)}
            </button>
          ))}
        </div>
      ) : null}
      {count === 0 ? <Empty>没有匹配的工具</Empty> : null}
      {[...families]
        .filter(([family]) => chosen === 'all' || chosen === family)
        .map(([family, items]) => (
          <section key={family} aria-label={`${familyName(family)}工具`}>
            <GroupName name={familyName(family)} count={items.length} />
            <div className="row-columns tool-rows">
              {items.map((tool) => {
                const use = toolUse(tool.name, tool.description);
                return tool.required ? (
                  <div key={tool.tool_id} className="setting-row">
                    <span className="tool-pin">
                      <AppIcon name="pin" size={14} />
                    </span>
                    <HintName name={tool.name} hint={`${use}，始终加载`} />
                  </div>
                ) : (
                  <SwitchRow
                    key={tool.tool_id}
                    checked={fixed.includes(tool.tool_id)}
                    disabled={disabled || !tool.available}
                    hint={tool.available ? use : `${use}，现在不可用`}
                    label={`${tool.name} 默认加载`}
                    name={tool.name}
                    onChange={(on) => onToggle(tool.tool_id, on)}
                  />
                );
              })}
            </div>
          </section>
        ))}
    </section>
  );
}
