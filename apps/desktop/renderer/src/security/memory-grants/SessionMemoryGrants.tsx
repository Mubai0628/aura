import { localTime } from '../../../../shared/local-time';
import { grantsNotRead, revokeFailure } from '../grant-words';
import { useEffect, useState } from 'react';
import type { MemorySessionConsentView } from '@aura/contracts/generated';
import { GrantList, GrantRow } from '../GrantList';

interface Loaded {
  key: string;
  grants?: MemorySessionConsentView[];
  error?: string;
}

function vaultLabel(grant: MemorySessionConsentView): string {
  return grant.scope.scope.kind === 'global' ? '全局记忆库' : '本项目记忆库';
}

/** A ReadOnly session's "本会话允许" answers for memory writes, one per Vault. */
export function SessionMemoryGrants({ sessionId, open }: { sessionId: string; open: boolean }) {
  const [loaded, setLoaded] = useState<Loaded>();
  const [reload, setReload] = useState(0);
  const [pending, setPending] = useState<string>();
  const [error, setError] = useState<string>();
  const key = `${sessionId}:${reload}`;
  useEffect(() => {
    if (!open) return;
    let live = true;
    void window.aura.v1
      .listMemorySessionConsents({ session_id: sessionId, include_inactive: true })
      .then((result) => {
        if (live)
          setLoaded(
            result.ok
              ? { key, grants: result.value }
              : { key, error: grantsNotRead('记忆批准', result.error) },
          );
      })
      .catch((reason: unknown) => {
        if (live) setLoaded({ key, error: grantsNotRead('记忆批准', reason) });
      });
    return () => {
      live = false;
    };
  }, [sessionId, open, key]);
  // An answer to an older request is not shown: the newer request is still loading.
  const current = loaded?.key === key ? loaded : undefined;
  const grants = current?.grants;
  const loadError = current?.error;
  async function revoke(grant: MemorySessionConsentView) {
    if (pending) return;
    setPending(grant.grant_id);
    setError(undefined);
    try {
      const result = await window.aura.v1.revokeMemorySessionConsent({
        session_id: sessionId,
        grant_id: grant.grant_id,
        expected_revision: grant.grant_revision,
      });
      if (!result.ok) setError(revokeFailure(result.error, '记忆批准', '它仍然有效'));
      setReload((value) => value + 1);
    } catch (reason) {
      setError(revokeFailure(reason, '记忆批准', '它仍然有效'));
      setReload((value) => value + 1);
    } finally {
      setPending(undefined);
    }
  }
  return (
    <GrantList
      label="记忆批准"
      name="记忆"
      problem={error ?? loadError}
      reading={!grants && !loadError}
      onRetry={() => {
        setError(undefined);
        setReload((value) => value + 1);
      }}
    >
      {grants?.map((grant) => (
        <GrantRow
          busy={pending === grant.grant_id}
          disabled={pending !== undefined}
          facts={['写入记忆', `批准于 ${localTime(grant.issued_at)}`]}
          key={grant.grant_id}
          name={vaultLabel(grant)}
          over={grant.in_force ? undefined : '已撤销'}
          revoke="撤销记忆批准"
          onRevoke={grant.in_force ? () => void revoke(grant) : undefined}
        />
      ))}
    </GrantList>
  );
}
