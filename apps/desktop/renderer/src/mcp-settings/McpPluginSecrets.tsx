import { useRef, useState } from 'react';
import type { McpServerView } from '@aura/contracts/generated';
import type { McpSecretInputHandle } from './McpSecretInput';
import { userMessage } from '../agent-session/user-message';
import { fillFirst } from './mcp-failure-words';
import { SecretRow } from './SecretRow';

type Secret = { label: string; secretId: string };

/** The secrets a plugin's server names: its secret environment variables and sign-in secret. */
function secrets(server: McpServerView): Secret[] {
  const { transport } = server.config;
  if (transport.type === 'stdio')
    return (transport.secret_environment ?? []).map((entry) => ({
      label: entry.name,
      secretId: entry.secret_id,
    }));
  if (transport.auth?.type === 'secret')
    return [{ label: '登录密钥', secretId: transport.auth.secret_id }];
  return [];
}

/**
 * A plugin's server is edited with its plugin, so its secrets are entered here, each into
 * the credential the plugin keeps for it. A value goes only on the secret channel.
 */
export function McpPluginSecrets({
  server,
  locked,
  onSaved,
}: {
  server: McpServerView;
  locked: boolean;
  onSaved: (message: string, alert: boolean) => void;
}) {
  const inputs = useRef(new Map<string, McpSecretInputHandle | null>());
  const [saving, setSaving] = useState<string>();
  const needed = secrets(server);
  if (!needed.length) return null;
  const missing = server.problems.some((problem) => problem.includes('密钥'));
  const save = async (secret: Secret) => {
    const bytes = inputs.current.get(secret.secretId)?.takeBytes();
    if (!bytes) {
      onSaved(fillFirst(secret.label), true);
      return;
    }
    setSaving(secret.secretId);
    try {
      const result = await window.aura.v1.setMcpSecret(
        { server_id: server.config.id, secret_id: secret.secretId },
        bytes,
      );
      if (result.ok) onSaved(`已保存 ${secret.label}`, false);
      else onSaved(userMessage(result.error, '密钥没有确认保存，请重新填写。'), true);
    } finally {
      setSaving(undefined);
    }
  };
  return (
    <div aria-label={`${server.config.display_name} 的密钥`} role="group">
      {needed.map((secret) => (
        <SecretRow
          key={secret.secretId}
          ref={(handle) => {
            inputs.current.set(secret.secretId, handle);
          }}
          disabled={locked || saving !== undefined}
          name={secret.label}
          saved={!missing}
          onSave={() => void save(secret)}
        />
      ))}
    </div>
  );
}
