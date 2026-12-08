import { grantsNotRead, revokeFailure } from './grant-words';
import { useEffect, useState } from 'react';
import type { FileSessionConsentView } from '@aura/contracts/generated';
import { GrantList, GrantRow } from './GrantList';

const ENDED: Record<Exclude<FileSessionConsentView['availability'], 'in_force'>, string> = {
  revoked: '已撤销',
  expired: '已到期',
  target_changed: '原路径的对象已变化，要重新批准',
  unavailable: '暂时核对不了目标',
  not_yet_valid: '尚未生效',
};

/** One finished load, tagged with the request it answers so a newer request shows as loading. */
interface LoadResult {
  key: string;
  grants?: FileSessionConsentView[];
  error?: string;
}

export function SessionFileGrants({ sessionId, open }: { sessionId: string; open: boolean }) {
  const [loaded, setLoaded] = useState<LoadResult>();
  const [error, setError] = useState<string>();
  const [pending, setPending] = useState<string>();
  const [reload, setReload] = useState(0);
  const requestKey = `${sessionId}:${reload}`;
  useEffect(() => {
    if (!open) return;
    let current = true;
    void window.aura.v1
      .listFileSessionConsents({ session_id: sessionId, include_inactive: true })
      .then((result) => {
        if (!current) return;
        setLoaded(
          result.ok
            ? { key: requestKey, grants: result.value }
            : { key: requestKey, error: grantsNotRead('文件批准', result.error) },
        );
      })
      .catch((reason: unknown) => {
        if (current)
          setLoaded({
            key: requestKey,
            error: grantsNotRead('文件批准', reason),
          });
      });
    return () => {
      current = false;
    };
  }, [sessionId, open, requestKey]);
  // A result for an older request is not shown: the newer request is still loading.
  const fresh = loaded?.key === requestKey ? loaded : undefined;
  const grants = fresh?.grants;
  const loadError = fresh?.error;

  async function revoke(grant: FileSessionConsentView) {
    if (pending) return;
    setPending(grant.grant_id);
    setError(undefined);
    try {
      const result = await window.aura.v1.revokeFileSessionConsent({
        session_id: sessionId,
        grant_id: grant.grant_id,
        expected_revision: grant.grant_revision,
      });
      if (!result.ok) setError(revokeFailure(result.error, '文件批准', '它仍然有效'));
      setReload((value) => value + 1);
    } catch (reason) {
      setError(revokeFailure(reason, '文件批准', '它仍然有效'));
      setReload((value) => value + 1);
    } finally {
      setPending(undefined);
    }
  }
  return (
    <GrantList
      label="文件批准"
      name="文件"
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
          facts={[
            grant.scope.targets.some((target) => target.recursive) ? '目录及其下内容' : '',
            grant.scope.capabilities.some((cap) => /_(write|create|delete|move)$/.test(cap))
              ? '写入，含覆盖、删除、重命名'
              : '读取',
          ].filter(Boolean)}
          key={grant.grant_id}
          name={grant.scope.targets.map((target) => target.canonical_path).join('；')}
          over={grant.availability === 'in_force' ? undefined : ENDED[grant.availability]}
          revoke="撤销文件批准"
          onRevoke={grant.availability === 'revoked' ? undefined : () => void revoke(grant)}
        />
      ))}
    </GrantList>
  );
}
