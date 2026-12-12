import { usePendingSetting } from '../ui/setting-drafts';
import { useRef, useState } from 'react';
import type { PluginOption, PluginView } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import type { McpSecretInputHandle } from '../mcp-settings/McpSecretInput';
import { SecretRow } from '../mcp-settings/SecretRow';
import { fillFirst } from '../mcp-settings/mcp-failure-words';
import { FormRow, FormRows } from '../ui/FormRow';
import { GroupName } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';

const titled = (option: PluginOption) =>
  option.required ? `${option.title}（必填）` : option.title;

/**
 * The plugin's own settings: the text ones saved together, each secret one set on its own
 * channel and shown only as set. A typed secret never enters React state.
 */
export function PluginOptions({
  plugin,
  busy,
  onSaveText,
  onSetSecret,
  onClearSecret,
}: {
  plugin: PluginView;
  busy: boolean;
  onSaveText: (text: Record<string, string>) => Promise<boolean>;
  onSetSecret: (option: PluginOption, bytes: Uint8Array) => Promise<boolean>;
  onClearSecret: (option: PluginOption) => void;
}) {
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  // The secret setting whose 保存 was pressed with nothing typed.
  const [asked, setAsked] = useState<string>();
  const secrets = useRef(new Map<string, McpSecretInputHandle | null>());
  const options = plugin.options ?? [];
  const changed: Record<string, string> = {};
  for (const { option, text } of options) {
    const draft = drafts[option.key];
    if (option.kind === 'text' && draft !== undefined && draft.trim() !== (text ?? ''))
      changed[option.key] = draft.trim();
  }
  usePendingSetting({
    name: '插件设置',
    busy,
    dirty: Object.keys(changed).length > 0,
    save: () => onSaveText(changed),
  });
  const pendingSecrets = () =>
    options.filter(
      ({ option }) => option.kind !== 'text' && secrets.current.get(option.key)?.hasDraft(),
    );
  usePendingSetting({
    name: '插件密钥',
    busy,
    dirty: () => pendingSecrets().length > 0,
    save: async () => {
      for (const { option } of pendingSecrets()) {
        const bytes = secrets.current.get(option.key)?.takeBytes();
        if (!bytes || !(await onSetSecret(option, bytes))) return false;
      }
      return true;
    },
  });
  if (!options.length) return null;
  const texts = options.filter((value) => value.option.kind === 'text');
  return (
    <section aria-label="设置">
      <GroupName name="设置">
        {texts.length ? (
          <Stone
            disabled={busy || Object.keys(changed).length === 0}
            label="保存设置"
            onClick={() => onSaveText(changed)}
          >
            <AppIcon name="check" />
          </Stone>
        ) : null}
      </GroupName>
      <FormRows>
        {options.map(({ option, text, set }) =>
          option.kind === 'text' ? (
            <FormRow
              wide
              hint={option.description ?? undefined}
              key={option.key}
              name={titled(option)}
            >
              <input
                className="small-field"
                disabled={busy}
                maxLength={2000}
                type="text"
                value={drafts[option.key] ?? text ?? ''}
                onChange={(event) => {
                  const value = event.currentTarget.value;
                  setDrafts((known) => ({ ...known, [option.key]: value }));
                }}
              />
            </FormRow>
          ) : (
            <SecretRow
              key={option.key}
              ref={(handle) => {
                secrets.current.set(option.key, handle);
              }}
              disabled={busy}
              hint={option.description ?? undefined}
              issue={
                asked === option.key ? (
                  <small className="field-validation-error" role="alert">
                    {fillFirst(option.title)}
                  </small>
                ) : null
              }
              label={titled(option)}
              name={option.title}
              saved={set === true}
              onClear={set ? () => onClearSecret(option) : undefined}
              onSave={() => {
                const bytes = secrets.current.get(option.key)?.takeBytes();
                setAsked(bytes ? undefined : option.key);
                if (bytes) onSetSecret(option, bytes);
              }}
            />
          ),
        )}
      </FormRows>
    </section>
  );
}
