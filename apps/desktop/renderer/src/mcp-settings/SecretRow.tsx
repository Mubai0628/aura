import { forwardRef, type ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { FormRow } from '../ui/FormRow';
import { Stone } from '../ui/Stone';
import { McpSecretInput, type McpSecretInputHandle } from './McpSecretInput';

/** One secret that is saved on its own: its name, the field and the buttons. */
export const SecretRow = forwardRef<
  McpSecretInputHandle,
  {
    name: string;
    label?: string | undefined;
    hint?: string | undefined;
    saved: boolean;
    disabled: boolean;
    issue?: ReactNode;
    onSave: () => void;
    /** Removes the saved one. */
    onClear?: (() => void) | undefined;
  }
>(function SecretRow(
  { name, label = name, hint, saved, disabled, issue, onSave, onClear },
  forwarded,
) {
  return (
    <FormRow plain wide hint={hint} issue={issue} name={label}>
      <McpSecretInput ref={forwarded} disabled={disabled} label={label} saved={saved} />
      <Stone disabled={disabled} label={`保存 ${name}`} tip="保存" onClick={onSave}>
        <AppIcon name="check" />
      </Stone>
      {onClear ? (
        <Stone disabled={disabled} label={`清除 ${name}`} tip="清除" onClick={onClear}>
          <AppIcon name="eraser" />
        </Stone>
      ) : null}
    </FormRow>
  );
});
