import { userMessage } from '../agent-session/user-message';
import { SessionFileGrants } from './SessionFileGrants';
import { SessionMemoryGrants } from './memory-grants/SessionMemoryGrants';
import { SessionNetworkGrants } from './network-grants/SessionNetworkGrants';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Empty } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { GrantList, GrantRow } from './GrantList';
import { idFromBytes } from '../../../shared/id-encoding';
import { localTime } from '../../../shared/local-time';
import {
  CAPABILITY_TEXT,
  EXTERNAL_CAPABILITY_TEXT,
  GRANT_STATE_CHANGED,
  capabilityList,
  grantsNotRead,
  nativeRevokeFailure,
  revokeFailure,
} from './grant-words';
import type {
  ExternalGrantView,
  NativeSessionConsentView,
  RevokeNativeSessionConsentInput,
} from '@aura/contracts/generated';
import type { useSecurityControl } from '../security-control-store';
import './security-ui.css';

type DirectoryGrant = ExternalGrantView;

type DirectoryLoad =
  | { status: 'loading'; sessionId: string }
  | { status: 'error'; sessionId: string; message: string }
  | { status: 'ready'; sessionId: string; grants: DirectoryGrant[] };

/**
 * The reusable Native session consent, loaded from its own Core route.
 *
 * It is deliberately not merged into the directory list: the two authorizations
 * have different scope (a directory versus "this Shell, this session"), different
 * lifetime rules (a term versus until revoked, tightened or Core restarts) and
 * different explanations. Showing them as one list would make the withdrawal
 * buttons look equivalent when they are not.
 */
type NativeConsentLoad =
  | { status: 'loading'; sessionId: string }
  | { status: 'error'; sessionId: string; message: string }
  | { status: 'ready'; sessionId: string; consents: NativeSessionConsentView[] };

function directoryScope(grant: DirectoryGrant): string {
  if (grant.target_kind !== 'directory') return '单个文件';
  return grant.recursive_scope ? '目录及其下内容' : '目录和直接子项，不含更深层';
}

function inForce(grant: DirectoryGrant): boolean {
  return grant.availability === 'in_force';
}

function directoryTerm(grant: DirectoryGrant): string {
  const term = grant.term === 'workspace' ? '本工作区' : grant.term === 'turn' ? '本轮' : '本会话';
  return grant.expires_at ? `${term}，至 ${localTime(grant.expires_at)}` : term;
}

function consentShell(shell: 'cmd' | 'powershell'): string {
  return shell === 'cmd' ? 'CMD' : 'PowerShell';
}

/**
 * The Shells one consent authorizes. The tool the user first confirmed is another fact, and the
 * list says both.
 */
function consentShells(consent: NativeSessionConsentView): string {
  const ordered = (['powershell', 'cmd'] as const).filter((shell) =>
    consent.scope.shells.includes(shell),
  );
  return ordered.length === 0 ? 'PowerShell 与 CMD' : ordered.map(consentShell).join(' 与 ');
}

function consentAvailabilityLabel(availability: NativeSessionConsentView['availability']) {
  switch (availability) {
    case 'in_force':
      return undefined;
    case 'revoked':
      return '已撤销';
    case 'consumed':
      return '已用尽';
    case 'expired':
      return '已失效，权限变了或到期';
    case 'superseded':
      return '已失效，Core 已重启';
    case 'not_yet_valid':
      return '尚未生效';
    default:
      return '状态未知';
  }
}

export function SessionGrantDialog({
  security,
  sessionId,
  open = true,
  onClose,
  title = '会话授权管理',
  children,
}: {
  security: ReturnType<typeof useSecurityControl>;
  sessionId: string;
  /** The dialog stays mounted so "closed" always closes its native layer. */
  open?: boolean;
  onClose: () => void;
  title?: string;
  /** What else the conversation was allowed, listed first: a sub-agent's allowances. */
  children?: ReactNode;
}) {
  const [pending, setPending] = useState<string>();
  const [error, setError] = useState<string>();
  const [reload, setReload] = useState(0);
  const [directories, setDirectories] = useState<DirectoryLoad>({
    status: 'loading',
    sessionId,
  });
  const [consents, setConsents] = useState<NativeConsentLoad>({
    status: 'loading',
    sessionId,
  });
  // The management surface owns the command identity so a retry of the same
  // withdrawal is the same command, not a second one.
  const revokeCommands = useRef(new Map<string, string>());
  if (directories.sessionId !== sessionId) {
    setDirectories({ status: 'loading', sessionId });
  }
  if (consents.sessionId !== sessionId) {
    setConsents({ status: 'loading', sessionId });
  }
  useEffect(() => {
    if (!open) return;
    const session = sessionId;
    let current = true;
    void window.aura.v1
      .listExternalGrants({ session_id: session })
      .then((result) => {
        if (!current) return;
        if (!result.ok) {
          setDirectories({
            status: 'error',
            sessionId: session,
            message: grantsNotRead('目录授权', result.error),
          });
          return;
        }
        const rows = (result.value as DirectoryGrant[]).filter(inForce);
        setDirectories({ status: 'ready', sessionId: session, grants: rows });
      })
      .catch((reason: unknown) => {
        if (!current) return;
        setDirectories({
          status: 'error',
          sessionId: session,
          message: grantsNotRead('目录授权', reason),
        });
      });
    return () => {
      current = false;
    };
  }, [open, sessionId, reload]);
  useEffect(() => {
    if (!open) return;
    const session = sessionId;
    let current = true;
    void window.aura.v1
      .listNativeSessionConsents({ session_id: session, include_inactive: true })
      .then((result) => {
        if (!current) return;
        if (!result.ok) {
          setConsents({
            status: 'error',
            sessionId: session,
            message: grantsNotRead('Shell 运行批准', result.error),
          });
          return;
        }
        setConsents({
          status: 'ready',
          sessionId: session,
          consents: result.value as NativeSessionConsentView[],
        });
      })
      .catch((reason: unknown) => {
        if (!current) return;
        setConsents({
          status: 'error',
          sessionId: session,
          message: grantsNotRead('Shell 运行批准', reason),
        });
      });
    return () => {
      current = false;
    };
  }, [open, sessionId, reload]);
  // A switch to another conversation must never briefly expose the prior grant list.
  const ready = security.permission?.session_id === sessionId && !security.loading;
  const grants = ready ? security.grants.filter((grant) => grant.revoked_at === null) : [];
  const revokeConsent = async (consent: NativeSessionConsentView) => {
    if (pending !== undefined) return;
    setPending(consent.grant_id);
    setError(undefined);
    try {
      const existing = revokeCommands.current.get(consent.grant_id);
      const request: RevokeNativeSessionConsentInput = {
        session_id: sessionId,
        grant_id: consent.grant_id,
        expected_revision: consent.grant_revision,
        correlation_id: existing ?? idFromBytes('cor', crypto.getRandomValues(new Uint8Array(16))),
      };
      if (existing === undefined)
        revokeCommands.current.set(consent.grant_id, request.correlation_id);
      const result = await window.aura.v1.revokeNativeSessionConsent(request);
      if (!result.ok) {
        const message = nativeRevokeFailure(result.error);
        setError(message);
        if (message === GRANT_STATE_CHANGED) {
          // The grant moved on, so a press after reading it again is a new command.
          revokeCommands.current.delete(consent.grant_id);
          setConsents({ status: 'loading', sessionId });
          setReload((value) => value + 1);
        }
      } else {
        revokeCommands.current.delete(consent.grant_id);
        setConsents({ status: 'loading', sessionId });
        setReload((value) => value + 1);
      }
    } catch (reason) {
      setError(nativeRevokeFailure(reason));
    } finally {
      setPending(undefined);
    }
  };
  const revokeDirectory = async (id: string) => {
    if (pending !== undefined) return;
    setPending(id);
    setError(undefined);
    try {
      const result = await window.aura.v1.revokeExternalGrant({
        external_grant_id: id,
        session_id: sessionId,
      });
      if (!result.ok) setError(revokeFailure(result.error, '目录授权', '这个目录仍可访问'));
    } catch (reason) {
      setError(revokeFailure(reason, '目录授权', '这个目录仍可访问'));
    } finally {
      setDirectories({ status: 'loading', sessionId });
      setReload((value) => value + 1);
      setPending(undefined);
    }
  };
  const revoke = async (id: string) => {
    if (pending !== undefined) return;
    setPending(id);
    setError(undefined);
    try {
      await security.revokeGrant(id);
    } catch (reason) {
      setError(userMessage(reason, '撤销未提交。'));
    } finally {
      setPending(undefined);
    }
  };
  const readDirectories = directories.sessionId === sessionId ? directories : undefined;
  const readConsents = consents.sessionId === sessionId ? consents : undefined;
  const again = (set: (load: { status: 'loading'; sessionId: string }) => void) => () => {
    set({ status: 'loading', sessionId });
    setReload((value) => value + 1);
  };
  const shown = ready && readDirectories?.status === 'ready' ? readDirectories.grants : undefined;
  return (
    <SmallDialog className="session-grants" open={open} title={title} onClose={onClose}>
      {error === undefined ? null : <p role="alert">{error}</p>}
      {children}
      <SessionFileGrants key={sessionId} sessionId={sessionId} open={open} />
      <SessionNetworkGrants key={`network:${sessionId}`} sessionId={sessionId} open={open} />
      <SessionMemoryGrants key={`memory:${sessionId}`} sessionId={sessionId} open={open} />
      <GrantList
        label="目录与工作区授权"
        name="目录与工作区"
        problem={readDirectories?.status === 'error' ? readDirectories.message : undefined}
        reading={!shown && readDirectories?.status !== 'error'}
        onRetry={again(setDirectories)}
      >
        {shown && [
          ...shown.map((grant) => (
            <GrantRow
              busy={pending === grant.id}
              disabled={pending !== undefined}
              facts={[
                directoryScope(grant),
                directoryTerm(grant),
                capabilityList(grant.capabilities, EXTERNAL_CAPABILITY_TEXT),
              ]}
              key={grant.id}
              name={grant.display_path}
              revoke="撤销目录授权"
              shared={grant.term === 'workspace'}
              onRevoke={() => void revokeDirectory(grant.id)}
            />
          )),
          ...grants.map((grant) => (
            <GrantRow
              busy={pending === grant.id}
              disabled={pending !== undefined}
              key={grant.id}
              name={capabilityList(grant.capabilities, CAPABILITY_TEXT)}
              revoke="撤销"
              shared
              onRevoke={() => void revoke(grant.id)}
            />
          )),
        ]}
      </GrantList>
      <GrantList
        label="Shell 运行批准"
        name="Shell 运行"
        problem={readConsents?.status === 'error' ? readConsents.message : undefined}
        reading={readConsents === undefined || readConsents.status === 'loading'}
        onRetry={again(setConsents)}
      >
        {readConsents?.status === 'ready'
          ? readConsents.consents.map((consent) => (
              <GrantRow
                busy={pending === consent.grant_id}
                disabled={pending !== undefined}
                facts={[
                  `首次批准 ${consentShell(consent.scope.approved_shell)}`,
                  consent.scope.lifetime === 'session'
                    ? '本会话有效'
                    : '旧版批准，Aura Core 重启或权限设置变化后失效',
                  `批准于 ${localTime(consent.issued_at)}`,
                ]}
                key={consent.grant_id}
                name={consentShells(consent)}
                over={consentAvailabilityLabel(consent.availability)}
                revoke="撤销 Shell 运行批准"
                onRevoke={
                  consent.availability === 'in_force'
                    ? () => void revokeConsent(consent)
                    : undefined
                }
              />
            ))
          : undefined}
      </GrantList>
      <div className="grants-none">
        <Empty>没有授权</Empty>
      </div>
    </SmallDialog>
  );
}
