import { useState } from 'react';
import type { AppUpdatePhase } from '../../../shared/app-updates';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { formatBytes } from '../files/file-reads';
import { ToolIcon } from '../tool-icon';
import { dayTime } from '../ui/dates';
import { SettingsPage, Tile } from '../ui/SettingsPage';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { Stone } from '../ui/Stone';
import { ReleaseNotes } from './ReleaseNotes';
import { RollbackDialog } from './RollbackDialog';
import { RestartUpdateDialog } from './RestartUpdateDialog';
import { useAppUpdates } from './useAppUpdates';
import './about-updates.css';

const PHASE_LABELS: Record<AppUpdatePhase, string> = {
  idle: '尚未检查',
  checking: '正在检查更新',
  up_to_date: '已是最新版本',
  available: '发现新版本',
  downloading: '正在下载',
  paused: '下载已暂停',
  applying: '正在校验与安装',
  ready: '等待重启',
  error: '更新失败',
};

/**
 * 设置 → 关于与更新: the version, its updates and the way back to the one before, beside what the
 * released versions brought.
 */
export function AboutUpdates() {
  const { state, error, pending, send } = useAppUpdates();
  const [confirmation, setConfirmation] = useState<{
    kind: 'restart' | 'rollback';
    version: string;
  }>();
  const waiting = state?.waiting;
  const previous = state?.previous;
  const supported = state?.available === true;
  const working =
    state !== undefined && ['checking', 'downloading', 'applying'].includes(state.phase);
  const blocked = !supported || working || pending !== undefined;
  const canPause =
    supported && state.phase === 'downloading' && (pending === undefined || pending === 'download');
  // Main words the network steps' failures itself; what is left is the setup program's.
  const failure =
    error ??
    (state?.error
      ? userMessage(state.error, '更新没有完成，请稍后重试；仍然失败时请重新运行安装程序修复。')
      : undefined);
  const status = !state
    ? '正在读取版本'
    : !supported
      ? '此版本不支持应用内更新'
      : state.phase === 'paused' && state.error
        ? '下载中断'
        : PHASE_LABELS[state.phase];
  const tone = failure
    ? 'danger'
    : state?.phase === 'up_to_date'
      ? 'success'
      : state?.phase === 'available' || state?.waiting
        ? 'active'
        : undefined;
  const notice = state?.notice;
  const progress = state?.progress;
  const confirmRestart = async () => {
    if (blocked || confirmation?.kind !== 'restart' || confirmation.version !== state?.waiting)
      return;
    if (await send({ command: 'restart' })) setConfirmation(undefined);
  };
  const confirmRollback = async (restoreData: boolean) => {
    if (blocked || confirmation?.kind !== 'rollback' || confirmation.version !== state?.previous)
      return false;
    const ok = await send({ command: 'roll_back', restore_data: restoreData });
    if (ok) setConfirmation(undefined);
    return ok;
  };

  const next = waiting ?? (state?.latest ? state.latest.version : undefined);
  const offered =
    state?.latest &&
    state.waiting !== state.latest.version &&
    state.phase !== 'downloading' &&
    state.phase !== 'applying';
  return (
    <SettingsPage title="关于与更新">
      {notice ? (
        <div className="tile update-notice" role="alert">
          <div className="setting-row">
            <strong className="setting-row-name">
              {notice.going_back ? '回退没有成功' : '更新没有成功'}：{notice.version}{' '}
              没能启动，已回到 {notice.kept_version}
            </strong>
            <button
              className="button is-small"
              disabled={!supported || pending !== undefined}
              onClick={() => void send({ command: 'dismiss_notice' })}
              type="button"
            >
              知道了
            </button>
          </div>
          <p>
            {userMessage(
              notice.detail,
              '版本未能正常启动，请检查安装状态；仍然失败时请重新运行安装程序修复。',
            )}
          </p>
        </div>
      ) : null}
      <div className="about-page">
        <Tile label="Aura 版本" className="about-version">
          <div className="about-name">
            <strong>Aura {state?.current || '—'}</strong>
            <div className="about-stones">
              {offered ? (
                <Stone
                  disabled={blocked}
                  label={state.phase === 'paused' ? '继续下载' : '下载更新'}
                  tone="ink"
                  onClick={() => void send({ command: 'download' })}
                >
                  <AppIcon name="arrow-down" />
                </Stone>
              ) : null}
              {state?.phase === 'downloading' ? (
                <Stone
                  busy={pending === 'pause'}
                  disabled={!canPause}
                  label="暂停下载"
                  onClick={() => void send({ command: 'pause' })}
                >
                  <ToolIcon name="pause" size={16} />
                </Stone>
              ) : null}
              {waiting ? (
                <Stone
                  disabled={blocked}
                  label="重启并更新"
                  tone="ink"
                  onClick={() => setConfirmation({ kind: 'restart', version: waiting })}
                >
                  <AppIcon name="bolt" />
                </Stone>
              ) : null}
              <Stone
                busy={state?.phase === 'checking'}
                disabled={blocked}
                label="检查更新"
                onClick={() => void send({ command: 'check' })}
              >
                <AppIcon name="refresh" />
              </Stone>
            </div>
          </div>
          <ValueRow name="更新">
            <span aria-live="polite" className="setting-value" data-tone={tone}>
              {status}
            </span>
            {next && next !== state?.current ? <span className="tag">{next}</span> : null}
          </ValueRow>
          {progress && (state?.phase === 'downloading' || state?.phase === 'paused') ? (
            <div className="setting-row update-progress">
              <progress
                aria-label="更新下载进度"
                max={progress.total > 0 ? progress.total : undefined}
                value={progress.total > 0 ? Math.min(progress.done, progress.total) : undefined}
              />
              <span className="setting-value">
                {formatBytes(progress.done)}
                {progress.total > 0 ? ` / ${formatBytes(progress.total)}` : ''}
              </span>
            </div>
          ) : null}
          {failure ? <p role="alert">{failure}</p> : null}
          {!state || error ? (
            <button
              className="button is-small"
              disabled={pending !== undefined}
              onClick={() => void send({ command: 'state' })}
              type="button"
            >
              重新读取状态
            </button>
          ) : null}
          {state?.cleanup_pending ? (
            <div className="setting-row">
              <span className="setting-row-name" role="status">
                更新缓存没清理完，可以照常重启
              </span>
              <Stone
                busy={pending === 'retry_cleanup'}
                disabled={blocked}
                label="重试清理更新缓存"
                tip="重试清理"
                onClick={() => void send({ command: 'retry_cleanup' })}
              >
                <AppIcon name="eraser" />
              </Stone>
            </div>
          ) : null}
          {state?.checked_at ? (
            <ValueRow name="上次检查">
              <span className="setting-value">{dayTime(state.checked_at)}</span>
            </ValueRow>
          ) : null}
          <ValueRow name="上一版本">
            <span className="setting-value">{previous ?? '没有'}</span>
            <Stone
              disabled={blocked || !previous}
              label="回到上一版本"
              tip={previous ? `回到 ${previous}` : '回到上一版本'}
              onClick={() => {
                if (previous) setConfirmation({ kind: 'rollback', version: previous });
              }}
            >
              <ToolIcon name="undo-2" size={16} />
            </Stone>
          </ValueRow>
          <SwitchRow
            checked={state === undefined ? undefined : state.auto_check === true}
            disabled={blocked}
            name="自动检查更新"
            onChange={(enabled) => void send({ command: 'set_auto_check', enabled })}
          />
        </Tile>
        <ReleaseNotes state={state} />
      </div>
      {confirmation?.kind === 'restart' ? (
        <RestartUpdateDialog
          busy={pending === 'restart'}
          error={failure}
          onCancel={() => setConfirmation(undefined)}
          onConfirm={() => void confirmRestart()}
          version={confirmation.version}
          valid={supported && !working && confirmation.version === waiting}
        />
      ) : null}
      {confirmation?.kind === 'rollback' ? (
        <RollbackDialog
          busy={pending === 'roll_back'}
          error={failure}
          onCancel={() => setConfirmation(undefined)}
          needsData={state?.rollback_needs_data ?? false}
          onConfirm={confirmRollback}
          target={confirmation.version}
          valid={supported && !working && confirmation.version === previous}
        />
      ) : null}
    </SettingsPage>
  );
}
