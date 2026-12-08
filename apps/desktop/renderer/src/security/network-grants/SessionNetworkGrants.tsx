import { localTime } from '../../../../shared/local-time';
import { grantsNotRead, revokeFailure } from '../grant-words';
import { useEffect, useState } from 'react';
import type { NetworkSessionConsentView } from '@aura/contracts/generated';
import { GrantList, GrantRow } from '../GrantList';
import { packageDisplayName, usePackageSummaries } from '../../tool-packages/package-labels';

const ENDED = {
  revoked: '已撤销',
  expired: '已到期',
  not_yet_valid: '尚未生效',
} as const;
const CALLERS: Record<string, string> = {
  git: 'Git 普通推送',
  built_in_shells: 'Shell 联网',
  package_tools: '工具包',
};

interface Loaded {
  key: string;
  grants?: NetworkSessionConsentView[];
  error?: string;
}

export function SessionNetworkGrants({ sessionId, open }: { sessionId: string; open: boolean }) {
  const [loaded, setLoaded] = useState<Loaded>();
  const [reload, setReload] = useState(0);
  const [pending, setPending] = useState<string>();
  const [message, setMessage] = useState<string>();
  const key = `${sessionId}:${reload}`;
  useEffect(() => {
    if (!open) return;
    let live = true;
    void window.aura.v1
      .listNetworkSessionConsents({ session_id: sessionId, include_inactive: true })
      .then((result) => {
        if (live)
          setLoaded(
            result.ok
              ? { key, grants: result.value }
              : { key, error: grantsNotRead('联网批准', result.error) },
          );
      })
      .catch((reason: unknown) => {
        if (live) setLoaded({ key, error: grantsNotRead('联网批准', reason) });
      });
    return () => {
      live = false;
    };
  }, [sessionId, open, key]);
  const current = loaded?.key === key ? loaded : undefined;
  const packages = usePackageSummaries(
    open && (loaded?.grants?.some((grant) => grant.scope.caller === 'package_tools') ?? false),
  );
  async function revoke(grant: NetworkSessionConsentView) {
    if (pending) return;
    setPending(grant.grant_id);
    setMessage('正在撤销并停止依赖此批准的请求…');
    try {
      const result = await window.aura.v1.revokeNetworkSessionConsent({
        session_id: sessionId,
        grant_id: grant.grant_id,
        expected_revision: grant.grant_revision,
      });
      setMessage(
        result.ok
          ? '已撤销；依赖此批准且需要停止的请求已确认停止。'
          : revokeFailure(result.error, '联网批准', '它仍然有效'),
      );
      setReload((value) => value + 1);
    } catch (reason) {
      setMessage(revokeFailure(reason, '联网批准', '它仍然有效'));
      setReload((value) => value + 1);
    } finally {
      setPending(undefined);
    }
  }
  const destination = ({ scope: { destinations } }: NetworkSessionConsentView) => {
    if (typeof destinations !== 'object') return '全部目标';
    if ('git' in destinations) {
      const { remote_url: url, remote_branch: branch, repository } = destinations.git.target;
      return `${url} → ${branch}（仓库 ${repository.hex.slice(0, 12)}）`;
    }
    if (!('package' in destinations)) return '全部目标';
    const { package_id: id, package_fingerprint: fingerprint } = destinations.package;
    return `「${packageDisplayName(packages, id)}」（内容指纹 ${fingerprint.hex.slice(0, 12)}）`;
  };
  return (
    <GrantList
      label="联网批准"
      name="联网"
      problem={current?.error}
      reading={!current}
      said={message}
      onRetry={() => setReload((value) => value + 1)}
    >
      {current?.grants?.map((grant) => (
        <GrantRow
          busy={pending === grant.grant_id}
          disabled={pending !== undefined}
          facts={[
            destination(grant),
            grant.expires_at ? `到期 ${localTime(grant.expires_at)}` : '本会话有效',
          ]}
          key={grant.grant_id}
          name={CALLERS[grant.scope.caller] ?? '普通网络工具'}
          over={grant.availability === 'in_force' ? undefined : ENDED[grant.availability]}
          revoke="撤销联网批准"
          onRevoke={grant.availability === 'in_force' ? () => void revoke(grant) : undefined}
        />
      ))}
    </GrantList>
  );
}
