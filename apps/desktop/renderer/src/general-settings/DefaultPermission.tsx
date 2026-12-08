import type { PermissionDefaults, PermissionMode } from '@aura/contracts/generated';
import { useEffect, useRef, useState } from 'react';
import { userMessage } from '../agent-session/user-message';
import type { NotificationInput } from '../notification-center-store';
import { FULL_ACCESS_DELETES } from '../security/full-access-notice';
import { GuardedChoice } from '../ui/GuardedChoice';

const MODES = [
  ['read_only', '只读'],
  ['workspace_read_write', '工作区读写'],
  ['full_access', '完全访问'],
] as const satisfies readonly (readonly [PermissionMode, string])[];

/** Why the defaults were not read, that nothing changed, and what happens next. */
function readFailure(reason: unknown): string {
  const code =
    typeof reason === 'object' && reason !== null ? Reflect.get(reason, 'code') : undefined;
  if (code === 'ipc.transport_lost')
    return '与 Aura Core 的连接中断，默认权限没有改变；连接恢复后会重新读取。';
  if (code === 'ipc.handler_overloaded') return 'Aura Core 正忙，默认权限没有改变；请稍后重试。';
  return `${userMessage(reason, '默认权限读取失败。')}默认权限没有改变。`;
}

/** What a new conversation may do; 完全访问 is asked about first. */
export function DefaultPermission({
  coreReady,
  onNotify,
}: {
  coreReady: boolean;
  onNotify: (notification: NotificationInput) => void;
}) {
  const [snapshot, setSnapshot] = useState<PermissionDefaults>();
  /** What was chosen, until Core has answered. */
  const [chosen, setChosen] = useState<PermissionMode>();
  const [error, setError] = useState<string>();
  const [readFailed, setReadFailed] = useState(false);
  const [reload, setReload] = useState(0);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  // Read whenever Core is ready, so a read cut off by a lost connection is made again once it is
  // back.
  useEffect(() => {
    if (!coreReady) return;
    let live = true;
    const failed = (reason: unknown) => {
      if (!live) return;
      setError(readFailure(reason));
      setReadFailed(true);
    };
    void window.aura.v1.getPermissionDefaults().then((result) => {
      if (!live) return;
      if (!result.ok) return failed(result.error);
      setSnapshot(result.value);
      setError(undefined);
      setReadFailed(false);
    }, failed);
    return () => {
      live = false;
    };
  }, [coreReady, reload]);

  const save = async (mode: PermissionMode) => {
    if (snapshot === undefined || chosen !== undefined) return;
    setChosen(mode);
    setError(undefined);
    try {
      const result = await window.aura.v1.setPermissionDefaults({
        expected_revision: snapshot.revision,
        mode,
      });
      if (!mounted.current) return;
      if (result.ok) {
        setSnapshot(result.value);
        onNotify({
          title: '默认权限已保存',
          message: '只影响以后新建的会话。',
          tone: 'success',
          dedupeKey: `permission-defaults:${result.value.revision}`,
        });
        return;
      }
      setError(userMessage(result.error, '默认权限没有保存，请刷新后重试。'));
      const latest = await window.aura.v1.getPermissionDefaults();
      if (mounted.current && latest.ok) setSnapshot(latest.value);
    } catch (reason) {
      if (mounted.current) setError(userMessage(reason, '保存失败，请重新读取后确认。'));
    } finally {
      if (mounted.current) setChosen(undefined);
    }
  };
  return (
    <>
      <GuardedChoice
        about={`以后新建的会话将允许工具联网和上传文件。已有会话不会改变，也不会自动授予管理员权限。${FULL_ACCESS_DELETES}`}
        ask="删除、下载和联网都不再询问？"
        disabled={snapshot === undefined || chosen !== undefined}
        guarded="full_access"
        hint="只影响之后新建的会话"
        label="新会话默认权限"
        name="默认权限"
        options={MODES}
        value={chosen ?? snapshot?.mode}
        yes="默认完全访问"
        onChange={(mode) => void save(mode)}
      />
      {error === undefined ? null : (
        <p role="alert">
          {error}
          {readFailed ? (
            <button
              className="button is-small"
              type="button"
              onClick={() => {
                setError(undefined);
                setReadFailed(false);
                setReload((value) => value + 1);
              }}
            >
              重试
            </button>
          ) : null}
        </p>
      )}
    </>
  );
}
