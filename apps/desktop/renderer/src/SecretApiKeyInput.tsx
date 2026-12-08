import type { EndpointCredentialStatus } from '@aura/contracts/generated';
import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from 'react';

export interface SecretApiKeyInputHandle {
  clear(): void;
  hasDraft(): boolean;
  takeBytes(): Uint8Array | undefined;
}

interface SecretApiKeyInputProps {
  disabled?: boolean;
  onDraftStateChange?: (hasDraft: boolean) => void;
  status: EndpointCredentialStatus | undefined;
}

export const SecretApiKeyInput = forwardRef<SecretApiKeyInputHandle, SecretApiKeyInputProps>(
  function SecretApiKeyInput({ disabled = false, onDraftStateChange, status }, forwardedRef) {
    const inputRef = useRef<HTMLInputElement>(null);
    const [whitespaceWarning, setWhitespaceWarning] = useState(false);
    const saved = status?.state === 'configured';

    const clear = useCallback(() => {
      if (inputRef.current !== null) inputRef.current.value = '';
      setWhitespaceWarning(false);
      onDraftStateChange?.(false);
    }, [onDraftStateChange]);

    useImperativeHandle(
      forwardedRef,
      () => ({
        clear,
        hasDraft: () => inputRef.current?.value.length !== 0,
        takeBytes: () => {
          const value = inputRef.current?.value;
          if (value === undefined || value.length === 0) return undefined;
          const bytes = new TextEncoder().encode(value);
          clear();
          return bytes;
        },
      }),
      [clear],
    );

    useEffect(() => {
      const input = inputRef.current;
      return () => {
        if (input !== null) {
          input.value = '';
        }
      };
    }, []);

    const updateDraftFacts = () => {
      const value = inputRef.current?.value ?? '';
      onDraftStateChange?.(value.length > 0);
      setWhitespaceWarning(value.startsWith(' ') || value.endsWith(' '));
    };

    return (
      <label className="form-row is-grow">
        <span className="form-row-name">API Key</span>
        <span className="form-row-field">
          <input
            aria-describedby={whitespaceWarning ? 'api-key-whitespace-warning' : undefined}
            autoCapitalize="none"
            autoComplete="off"
            className="small-field"
            disabled={disabled}
            onInput={updateDraftFacts}
            placeholder={saved ? '••••••••••••••••' : '未保存'}
            ref={inputRef}
            spellCheck={false}
            type="password"
          />
        </span>
        {whitespaceWarning ? (
          <small className="field-validation-error" id="api-key-whitespace-warning">
            首尾有空格，会原样保存
          </small>
        ) : null}
      </label>
    );
  },
);
