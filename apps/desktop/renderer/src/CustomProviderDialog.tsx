import { useState } from 'react';
import { AppIcon } from './app-icons';
import type { NotificationInput } from './notification-center-store';
import { modelFailureText } from './provider-connection/model-failure-words';
import { SmallDialog } from './ui/SmallDialog';
import { Stone } from './ui/Stone';

/** A provider of the user's own starts with its name. */
export function CustomProviderDialog({
  expectedRevision,
  onClose,
  onNotify,
  onSaved,
  writeUnavailableReason,
}: {
  expectedRevision: string;
  onClose: () => void;
  onNotify: (notification: NotificationInput) => void;
  onSaved: () => Promise<void>;
  writeUnavailableReason?: string | undefined;
}) {
  const [name, setName] = useState('');
  const [saving, setSaving] = useState(false);
  const blocked = name.trim() === '' || saving || writeUnavailableReason !== undefined;

  const save = async () => {
    if (blocked) return false;
    setSaving(true);
    const result = await window.aura.v1.createModelProvider({
      expected_revision: expectedRevision,
      input: { display_name: name, source: { catalog_provider_id: null, type: 'custom' } },
    });
    if (!result.ok) {
      onNotify({
        dedupeKey: `model-provider-create:${result.error.code}`,
        message: modelFailureText(result.error),
        title: '提供商未保存',
        tone: 'danger',
      });
      setSaving(false);
      return false;
    }
    await onSaved();
    onNotify({
      dedupeKey: `model-provider-created:${result.value.value.id}`,
      message: `${result.value.value.display_name} 已保存，现在可以添加连接。`,
      title: '提供商已添加',
      tone: 'success',
    });
    return true;
  };

  return (
    <SmallDialog
      editor={{
        name: '提供商名称',
        dirty: name.trim() !== '',
        save,
        blocked: writeUnavailableReason,
      }}
      locked={saving}
      className="name-dialog"
      title="添加提供商"
      onClose={onClose}
    >
      <form
        className="setting-row"
        onSubmit={(event) => {
          event.preventDefault();
          void save().then((ok) => {
            if (ok) onClose();
          });
        }}
      >
        <input
          aria-label="提供商名称"
          autoComplete="off"
          className="line-field"
          placeholder="名称"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
        <Stone
          busy={saving}
          disabled={blocked}
          label="保存提供商"
          submit
          tip={writeUnavailableReason}
          tone="ink"
        >
          <AppIcon name="check" />
        </Stone>
      </form>
      {writeUnavailableReason === undefined ? null : <p role="status">{writeUnavailableReason}</p>}
    </SmallDialog>
  );
}
