import { SettingsBoundary } from './ui/unsaved-settings';
import { useSettingsLeave } from './ui/setting-drafts';
import { ConfigRecoveryPanel } from './settings-recovery/ConfigRecoveryPanel';
import { ProjectionCompatibilityNotice } from './ProjectionCompatibilityNotice';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import { AppIcon } from './app-icons';
import type { CoreStatusPresentation, SettingsSection } from './app-shell-types';
import { ModelSettings } from './ModelSettings';
import { SettingsNavigation } from './SettingsNavigation';
import { ToolSettings } from './ToolSettings';
import { GeneralSettings } from './general-settings/GeneralSettings';
import { AdvancedSettings } from './advanced-settings/AdvancedSettings';
import { ArchiveSettings } from './session-lifecycle/ArchiveSettings';
import { MemorySettings } from './memory-settings/MemorySettings';
import { PersonalInstructionsSettings } from './personal-instructions/PersonalInstructionsSettings';
import { prefetchPersonalInstructions } from './personal-instructions/instructions-cache';
import { CommandSettings } from './command-settings/CommandSettings';
import { AgentTeamSettings } from './agent-settings/AgentTeamSettings';
import { HookSettings } from './hook-settings/HookSettings';
import { McpSettings } from './mcp-settings/McpSettings';
import { PluginSettings } from './plugin-settings/PluginSettings';
import { SkillSettings } from './skill-settings/SkillSettings';
import { AboutUpdates } from './app-updates/AboutUpdates';
import { StorageSettings } from './storage-settings/StorageSettings';
import { ShortcutSettings } from './shortcut-settings/ShortcutSettings';
import { useShortcuts } from './shortcuts/shortcut-store';
import { useWindowShortcuts } from './shortcuts/useShortcut';
import type { WorkspaceId } from '@aura/contracts/generated';
import { useSecurityControl } from './security-control-store';
import type { NotificationInput } from './notification-center-store';

type SecurityControl = ReturnType<typeof useSecurityControl>;

interface SettingsViewProps {
  leaveRef?: import('react').Ref<(move: () => void) => void>;
  coreReady: boolean;
  coreStatus: CoreStatusPresentation;
  onChangeSection: (section: SettingsSection) => void;
  onClose: (trigger?: HTMLElement | null) => void;
  onNotify: (notification: NotificationInput) => void;
  /** Withdraws the notices a state raised once it is fine again (key prefix). */
  onWithdrawNotice: (prefix: string) => void;
  section: SettingsSection;
  security: SecurityControl;
  workspaceId?: WorkspaceId | undefined;
}

export function SettingsView(props: SettingsViewProps) {
  return (
    <SettingsBoundary leaveRef={props.leaveRef}>
      <SettingsContent {...props} />
    </SettingsBoundary>
  );
}
function SettingsContent({
  coreReady,
  coreStatus,
  onChangeSection,
  onClose,
  onNotify,
  onWithdrawNotice,
  section,
  security,
  workspaceId,
}: SettingsViewProps) {
  const leave = useSettingsLeave();
  const [initialSection] = useState(section);
  const [sectionSwitched, setSectionSwitched] = useState(false);
  if (!sectionSwitched && section !== initialSection) {
    setSectionSwitched(true);
  }
  const select = (next: SettingsSection) => {
    if (next !== section) leave(() => onChangeSection(next));
  };
  const [query, setQuery] = useState('');
  const pane = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const shortcuts = useShortcuts();
  useWindowShortcuts({
    searchSettings: () => {
      searchRef.current?.focus();
      searchRef.current?.select();
    },
  });
  // Every section opens at its top, however far the last one was scrolled.
  useLayoutEffect(() => {
    if (pane.current) pane.current.scrollTop = 0;
  }, [section]);
  useEffect(() => {
    if (coreReady) prefetchPersonalInstructions();
  }, [coreReady]);
  return (
    <main className="settings-workspace" data-initial-entry={!sectionSwitched ? 'true' : undefined}>
      <header className="settings-header">
        <div className="settings-header-leading">
          <button
            className="settings-back-button"
            onClick={(event) => {
              const trigger = event.currentTarget;
              leave(() => onClose(trigger));
            }}
            type="button"
          >
            <AppIcon name="arrow-left" size={16} />
            返回会话
          </button>
          <div>
            <h1>设置</h1>
          </div>
        </div>
        <div className="settings-header-actions">
          <label className="settings-search field-frame">
            <AppIcon name="search" size={15} />
            <span className="sr-only">搜索设置</span>
            <input
              onChange={(event) => setQuery(event.target.value)}
              placeholder="搜索设置"
              ref={searchRef}
              type="search"
              value={query}
            />
            {shortcuts.searchSettings ? <kbd>{shortcuts.searchSettings}</kbd> : null}
          </label>
          <span
            className={`settings-core-status state-${coreStatus.tone}`}
            title={coreStatus.detail}
          >
            <span aria-hidden="true" />
            {coreStatus.label}
          </span>
        </div>
      </header>

      <div className="settings-layout">
        <SettingsNavigation query={query} section={section} onChange={select} />

        <div className="settings-content" ref={pane}>
          {section !== 'about' ? (
            <>
              <ProjectionCompatibilityNotice surface={section} />
              <ConfigRecoveryPanel coreReady={coreReady} />
            </>
          ) : null}
          {section === 'general' ? (
            <GeneralSettings coreReady={coreReady} onNotify={onNotify} security={security} />
          ) : null}
          {section === 'about' ? <AboutUpdates /> : null}
          {section === 'models' ? (
            <ModelSettings onNotify={onNotify} onWithdrawNotice={onWithdrawNotice} />
          ) : null}
          {section === 'tools' ? <ToolSettings /> : null}
          {section === 'advanced' ? <AdvancedSettings coreReady={coreReady} /> : null}
          {section === 'shortcuts' ? <ShortcutSettings coreReady={coreReady} /> : null}
          {section === 'archive' ? <ArchiveSettings /> : null}
          {section === 'storage' ? <StorageSettings coreReady={coreReady} /> : null}
          {section === 'personal-instructions' ? (
            <PersonalInstructionsSettings coreReady={coreReady} />
          ) : null}
          {section === 'memory' ? <MemorySettings coreReady={coreReady} /> : null}
          {section === 'commands' ? (
            <CommandSettings
              key={workspaceId ?? 'global'}
              coreReady={coreReady}
              workspaceId={workspaceId}
            />
          ) : null}
          {section === 'plugins' ? (
            <PluginSettings coreReady={coreReady} onOpenSection={select} />
          ) : null}
          {section === 'agents' ? <AgentTeamSettings coreReady={coreReady} /> : null}
          {section === 'hooks' ? <HookSettings coreReady={coreReady} /> : null}
          {section === 'mcp' ? <McpSettings coreReady={coreReady} /> : null}
          {section === 'skills' ? (
            <SkillSettings
              key={workspaceId ?? 'global'}
              coreReady={coreReady}
              workspaceId={workspaceId}
            />
          ) : null}
        </div>
      </div>
    </main>
  );
}
