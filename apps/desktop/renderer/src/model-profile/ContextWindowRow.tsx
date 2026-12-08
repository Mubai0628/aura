import type { ModelProfileConfig } from '@aura/contracts/generated';
import type { InputHTMLAttributes, ReactNode } from 'react';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { FormRow } from '../ui/FormRow';
import { Stone } from '../ui/Stone';
import { numberOrBlank } from './number-or-blank';
import type { ModelProfileDraft } from './useModelProfile';

/** The window a model really gets, and the ways back when it was corrected. */
export function ContextWindowRow({
  draft,
  field,
  issue,
  locked,
  profile,
}: {
  draft: ModelProfileDraft;
  field: InputHTMLAttributes<HTMLInputElement>;
  issue: ReactNode;
  locked: boolean;
  profile: ModelProfileConfig | undefined;
}) {
  const context = profile?.context;
  return (
    <FormRow issue={issue} name="上下文窗口" unit="token">
      <input
        {...field}
        min={1}
        type="number"
        value={draft.contextWindow}
        onChange={(event) => draft.setContextEdit(numberOrBlank(event.target.value))}
      />
      {context?.user_override_window_tokens == null ? null : (
        <Stone
          disabled={locked}
          label="清除用户修正"
          onClick={() => void draft.clearContext(false)}
        >
          <ToolIcon name="undo-2" />
        </Stone>
      )}
      {context?.runtime_corrected_window_tokens == null ? null : (
        <Stone
          disabled={locked}
          label="重置运行时修正"
          onClick={() => void draft.clearContext(true)}
        >
          <AppIcon name="eraser" />
        </Stone>
      )}
    </FormRow>
  );
}
