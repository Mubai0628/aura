import { useId, useState, type RefObject } from 'react';
import { AppIcon } from './app-icons';
import { CatalogEntryChoice } from './CatalogEntryChoice';
import type { ProfileField } from './model-profile-fields';
import { ContextWindowRow } from './model-profile/ContextWindowRow';
import { RequestFields } from './model-profile/RequestFields';
import { useModelProfile, type ModelProfileProps } from './model-profile/useModelProfile';
import type { ModelActions } from './model-settings/useModelActions';
import { ToolIcon } from './tool-icon';
import { FormRow, FormRows } from './ui/FormRow';
import { SmallDialog } from './ui/SmallDialog';
import { Stone } from './ui/Stone';
import { Ask } from './ui/Wipe';

/** One model's settings; its name is the dialog's title and can be typed into. */
export function ModelProfileDialog({
  actions,
  fallbackFocusRef,
  ...props
}: ModelProfileProps & {
  /** Deleting the model and taking its catalog entry again; both are there only for a saved one. */
  actions?: Pick<ModelActions, 'applyCatalogUpdate' | 'deleteProfile'> | undefined;
  fallbackFocusRef?: RefObject<HTMLElement | null> | undefined;
}) {
  const { endpoint, onClose, onNotify, onSaved, profile, settings, writeUnavailableReason } = props;
  const draft = useModelProfile(props);
  const id = useId();
  const [deleting, setDeleting] = useState(false);
  const locked = draft.busy || writeUnavailableReason !== undefined;
  const field = (name: ProfileField, label: string) => {
    const issue = draft.shownIssue(name);
    return {
      'aria-describedby': issue === undefined ? undefined : `${id}-${name}`,
      'aria-invalid': issue !== undefined,
      'aria-label': label,
      className: 'small-field',
    };
  };
  const issueOf = (name: ProfileField) => {
    const issue = draft.shownIssue(name);
    return issue === undefined ? null : (
      <small className="field-validation-error" id={`${id}-${name}`}>
        {issue}
      </small>
    );
  };
  const nameField = (
    <input
      {...field('display_name', '显示名称')}
      className={profile === undefined ? 'small-field' : 'line-field'}
      form={id}
      value={draft.displayName}
      onChange={(event) => {
        draft.markEdited('display_name');
        draft.setDisplayName(event.target.value);
      }}
    />
  );
  return (
    <SmallDialog
      ask={
        profile === undefined || actions === undefined ? undefined : (
          <Ask
            about="删除这个模型的配置；用到它的设置会一并清理。"
            question={`删除 ${profile.display_name}？`}
            yes="删除"
            onNo={() => setDeleting(false)}
            onYes={() =>
              void actions.deleteProfile(profile).then((gone) => {
                if (gone) onClose();
                else setDeleting(false);
              })
            }
          />
        )
      }
      asking={deleting}
      actions={
        <>
          {profile === undefined || actions === undefined ? null : (
            <>
              {profile.catalog ? (
                <Stone
                  disabled={locked}
                  label="更新目录快照"
                  side="below"
                  onClick={() => void actions.applyCatalogUpdate(profile)}
                >
                  <AppIcon name="refresh" />
                </Stone>
              ) : null}
              <Stone
                disabled={locked}
                label={`删除 ${profile.display_name}`}
                side="below"
                tip="删除模型"
                tone="danger"
                onClick={() => setDeleting(true)}
              >
                <ToolIcon name="trash" />
              </Stone>
            </>
          )}
          <Stone
            busy={draft.busy}
            disabled={!draft.valid || locked}
            form={id}
            label="保存模型"
            side="below"
            submit
            tip={draft.busy ? '保存中…' : (draft.saveBlocked ?? '保存')}
            tone="ink"
          >
            <AppIcon name="check" />
          </Stone>
        </>
      }
      className="model-dialog"
      fallbackFocusRef={fallbackFocusRef}
      heading={profile === undefined ? undefined : nameField}
      editor={{
        name: '模型配置',
        dirty: draft.changed,
        blocked: draft.saveBlocked,
        save: draft.save,
      }}
      locked={draft.busy}
      title={profile === undefined ? '添加模型' : `编辑 ${profile.display_name}`}
      onClose={onClose}
    >
      {writeUnavailableReason === undefined ? null : <p role="status">{writeUnavailableReason}</p>}
      <form
        id={id}
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          void draft.save().then((saved) => {
            if (saved) onClose();
          });
        }}
      >
        {profile === undefined ? null : issueOf('display_name')}
        <FormRows>
          <FormRow
            hint={`发给 ${endpoint.display_name} 的模型名`}
            issue={issueOf('provider_model_name')}
            name="模型标识"
          >
            <input
              {...field('provider_model_name', '模型标识')}
              disabled={profile !== undefined}
              type="text"
              value={draft.providerModelName}
              onChange={(event) => {
                draft.markEdited('provider_model_name');
                draft.setProviderModelName(event.target.value);
              }}
            />
          </FormRow>
          {profile === undefined ? (
            <FormRow issue={issueOf('display_name')} name="显示名称">
              {nameField}
            </FormRow>
          ) : (
            <CatalogEntryChoice
              disabled={locked}
              onNotify={onNotify}
              onSaved={onSaved}
              profile={profile}
              settings={settings}
            />
          )}
          <ContextWindowRow
            draft={draft}
            field={field('context_window', '上下文窗口')}
            issue={issueOf('context_window')}
            locked={locked}
            profile={profile}
          />
          {profile === undefined ? null : (
            <RequestFields draft={draft} field={field} issueOf={issueOf} locked={locked} />
          )}
          <FormRow name="备注" wide>
            <textarea
              aria-label="备注"
              maxLength={4096}
              placeholder="可选"
              rows={2}
              value={draft.notes}
              onChange={(event) => draft.setNotes(event.target.value)}
            />
          </FormRow>
        </FormRows>
      </form>
    </SmallDialog>
  );
}
