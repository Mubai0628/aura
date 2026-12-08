import { useState } from 'react';
import { AppIcon } from '../app-icons';
import { SecretApiKeyInput } from '../SecretApiKeyInput';
import { Stone } from '../ui/Stone';
import { Ask, Wipe } from '../ui/Wipe';
import { credentialProblem } from './credential-status';
import type { ProviderConnection } from './useProviderConnection';

/** A connection's API key: typed here, kept by Windows, never shown again. */
export function CredentialFields({ connection }: { connection: ProviderConnection }) {
  const {
    authScheme,
    busy,
    credentialStatus,
    dormantCredential,
    existingEndpoint,
    hasSecretDraft,
    secretInputRef,
    setHasSecretDraft,
    writesDisabled,
  } = connection;
  const [clearing, setClearing] = useState(false);
  const locked = busy || writesDisabled;
  const ask = (
    <Ask
      busy={busy}
      question="清除这个连接的 API Key？"
      yes="清除"
      onNo={() => setClearing(false)}
      onYes={() => {
        setClearing(false);
        void connection.clearCredential();
      }}
    />
  );
  if (authScheme === 'none') {
    if (dormantCredential === undefined) return null;
    return (
      <Wipe other={ask} over={clearing}>
        <div className="setting-row">
          <span className="setting-row-name" title="这个连接现在无需认证，保留的密钥不会发送。">
            已保留凭据，当前未使用
          </span>
          <Stone
            disabled={locked || dormantCredential.retained_state === 'reconciliation_required'}
            label="清除已保留凭据"
            tip="清除"
            onClick={() => setClearing(true)}
          >
            <AppIcon name="eraser" />
          </Stone>
        </div>
      </Wipe>
    );
  }
  const stuck = credentialStatus?.state === 'reconciliation_required';
  const problem = credentialProblem(credentialStatus);
  return (
    <>
      <Wipe other={ask} over={clearing}>
        <div className="setting-row">
          <SecretApiKeyInput
            disabled={locked || stuck}
            ref={secretInputRef}
            status={credentialStatus}
            onDraftStateChange={setHasSecretDraft}
          />
          {existingEndpoint === undefined ? null : (
            <>
              <Stone
                disabled={!hasSecretDraft || locked || stuck}
                label="保存 API Key"
                tone={hasSecretDraft ? 'ink' : undefined}
                onClick={() => void connection.saveCredential()}
              >
                <AppIcon name="check" />
              </Stone>
              <Stone
                disabled={
                  locked ||
                  credentialStatus === undefined ||
                  credentialStatus.state === 'unconfigured' ||
                  credentialStatus.state === 'cleared'
                }
                label="清除 API Key"
                onClick={() => setClearing(true)}
              >
                <AppIcon name="eraser" />
              </Stone>
            </>
          )}
        </div>
      </Wipe>
      {problem ? (
        <p className="field-validation-error" role="status">
          {problem}
        </p>
      ) : null}
    </>
  );
}
