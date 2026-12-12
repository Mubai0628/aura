import type {
  HookEntryView,
  McpServerView,
  PluginConfigureRequest,
  PluginOption,
  PluginPreview,
  PluginView,
} from '@aura/contracts/generated';
import { useState } from 'react';
import { AppIcon } from '../app-icons';
import type { SettingsSection } from '../app-shell-types';
import { ToolIcon } from '../tool-icon';
import { Facts } from '../ui/Mark';
import type { Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';
import { PluginContent } from './PluginContent';
import { PluginOptions } from './PluginOptions';
import { PluginRemote } from './PluginRemote';
import { PluginRuntime } from './PluginRuntime';
import { PluginService } from './PluginService';
import {
  bytesLabel,
  countsLabel,
  limitsLabel,
  pluginStateLabel,
  pluginTrust,
} from './plugin-labels';
import { usePluginPreview } from './usePluginPreview';

export type PluginAction =
  'enable' | 'disable' | 'untrust' | 'discard_update' | 'folder' | 'export' | 'uninstall';

/** What the plugin page saves for a plugin. */
export type PluginChange = Omit<PluginConfigureRequest, 'name' | 'expected_revision'>;

/**
 * One installed plugin: what it is, its settings, how what it brings runs, and what it brings.
 * A plugin that waits for trust shows its content without being asked.
 */
export function PluginDialog({
  plugin,
  busy,
  working,
  said,
  servers,
  hooks,
  onAction,
  onTrust,
  onOpenSection,
  onConfigure,
  onSetSecret,
  onClose,
}: {
  plugin: PluginView;
  busy: boolean;
  /** The action under way on this plugin, shown on its button. */
  working: string | undefined;
  said: Notice | undefined;
  servers: McpServerView[];
  hooks: HookEntryView[];
  onAction: (action: PluginAction) => void;
  onTrust: (preview: PluginPreview) => void;
  onOpenSection?: ((section: SettingsSection) => void) | undefined;
  onConfigure: (change: PluginChange, done: string) => Promise<boolean>;
  onSetSecret: (option: PluginOption, bytes: Uint8Array) => Promise<boolean>;
  onClose: () => void;
}) {
  const { name } = plugin;
  const { usable, needsTrust } = pluginTrust(plugin);
  const update = plugin.pending_update;
  const [asking, setAsking] = useState(false);
  const [opened, setOpened] = useState<'current' | 'update'>();
  const shown =
    opened === 'update' && update?.fingerprint
      ? 'update'
      : usable && (needsTrust || opened === 'current')
        ? 'current'
        : undefined;
  const { preview, problem } = usePluginPreview(
    name,
    shown,
    shown === 'update' ? update?.fingerprint : plugin.fingerprint,
  );
  return (
    <SmallDialog
      named
      className="plugin-dialog"
      title={name}
      said={said}
      actions={
        <>
          {usable && !needsTrust ? (
            <Stone
              aria-expanded={shown === 'current'}
              label="查看内容"
              side="below"
              onClick={() => setOpened(shown === 'current' ? undefined : 'current')}
            >
              <AppIcon name="eye" />
            </Stone>
          ) : null}
          <Stone disabled={busy} label="打开文件夹" side="below" onClick={() => onAction('folder')}>
            <ToolIcon name="folder-open" size={16} />
          </Stone>
          {usable ? (
            <Stone
              busy={working === 'export'}
              disabled={busy}
              label="导出"
              side="below"
              onClick={() => onAction('export')}
            >
              <ToolIcon name="external-link" size={16} />
            </Stone>
          ) : null}
          {plugin.trusted_fingerprint ? (
            <Stone
              busy={working === 'untrust'}
              disabled={busy}
              label="撤销信任"
              side="below"
              onClick={() => onAction('untrust')}
            >
              <ToolIcon name="circle-slash" size={16} />
            </Stone>
          ) : null}
          <Stone
            busy={working === 'uninstall'}
            disabled={busy}
            label={`卸载 ${name}`}
            side="below"
            tip="卸载"
            tone="danger"
            onClick={() => setAsking(true)}
          >
            <ToolIcon name="trash" size={16} />
          </Stone>
        </>
      }
      ask={
        <Ask
          about="删除 Aura 里的这份插件和它带来的全部内容；你当初导入的原文件夹或 ZIP 文件不受影响"
          busy={busy}
          question={`卸载 ${name}？它的内容、密钥与登录都会删除`}
          yes="卸载"
          onNo={() => setAsking(false)}
          onYes={() => {
            setAsking(false);
            onAction('uninstall');
          }}
        />
      }
      asking={asking}
      onClose={onClose}
    >
      {plugin.description ? <p>{plugin.description}</p> : null}
      {plugin.problems.length ? <p role="alert">{plugin.problems.join('；')}</p> : null}
      {plugin.warnings.length ? <p className="is-warning">{plugin.warnings.join('；')}</p> : null}
      {plugin.unsupported.length ? <p>Aura 不使用：{plugin.unsupported.join('；')}</p> : null}
      {update ? (
        <Update
          busy={busy}
          plugin={plugin}
          shown={shown === 'update'}
          update={update}
          onDiscard={() => onAction('discard_update')}
          onShow={() => setOpened(shown === 'update' ? undefined : 'update')}
        />
      ) : null}
      <Facts
        facts={[
          ['状态', pluginStateLabel(plugin)],
          ['版本', plugin.version],
          ['格式', plugin.layout === 'claude_code' ? 'Claude Code 插件' : undefined],
          ['作者', plugin.author],
          ['带来', countsLabel(plugin.counts)],
          ['上限', limitsLabel(plugin)],
          ['文件夹', plugin.development ? <code key="folder">{plugin.development}</code> : null],
          ['大小', `${plugin.file_count} 个文件，${bytesLabel(plugin.bytes)}`],
        ]}
      />
      {problem ? <p role="alert">{problem}</p> : null}
      {preview ? (
        <PluginContent
          busy={busy}
          preview={preview}
          onTrust={preview.pending || needsTrust ? () => onTrust(preview) : undefined}
        />
      ) : null}
      <PluginService
        plugin={plugin}
        busy={busy}
        onSwitch={(on) =>
          onConfigure(
            { service: on },
            on ? `已开启 ${name} 的后台服务` : `已关闭 ${name} 的后台服务`,
          )
        }
      />
      <PluginOptions
        plugin={plugin}
        busy={busy}
        onSaveText={(text) => onConfigure({ text }, `已保存 ${name} 的设置`)}
        onSetSecret={onSetSecret}
        onClearSecret={(option) =>
          onConfigure({ forget_secrets: [option.key] }, `已清除 ${option.title}`)
        }
      />
      <PluginRemote plugin={plugin} busy={busy} onConfigure={onConfigure} />
      <PluginRuntime servers={servers} hooks={hooks} onOpenSection={onOpenSection} />
    </SmallDialog>
  );
}

/** The version that was imported and waits to be looked at. */
function Update({
  plugin,
  update,
  shown,
  busy,
  onShow,
  onDiscard,
}: {
  plugin: PluginView;
  update: NonNullable<PluginView['pending_update']>;
  shown: boolean;
  busy: boolean;
  onShow: () => void;
  onDiscard: () => void;
}) {
  return (
    <div className="plugin-update" role="status">
      <div className="setting-row">
        <span className="setting-row-name">
          新版本 {update.version ?? ''} 等你信任，现在用的是 {plugin.version ?? '当前版本'}
        </span>
        {update.fingerprint ? (
          <Stone aria-expanded={shown} disabled={busy} label="查看新版本" onClick={onShow}>
            <AppIcon name="eye" />
          </Stone>
        ) : null}
        <Stone disabled={busy} label="放弃新版本" tone="danger" onClick={onDiscard}>
          <ToolIcon name="trash" size={16} />
        </Stone>
      </div>
      {update.problems.length ? <p role="alert">{update.problems.join('；')}</p> : null}
      {update.changed_servers?.length ? (
        <p>你改过配置、新版本也改了的服务器：{update.changed_servers.join('、')}</p>
      ) : null}
    </div>
  );
}
