import type { GitRuntimeStatusV1 } from '@aura/contracts/generated';
import { useCallback, useEffect, useRef, useState } from 'react';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { StateRow } from '../ui/SettingRow';
import { Tile } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { BUNDLED_POWERSHELL } from './bundled-shells';

/** Git's site did not open: where to go instead. */
const GIT_SITE_NOT_OPENED =
  '没能打开 Git 官网，请在浏览器中访问 https://git-scm.com/download/win 下载。';

/** The local Git and the shells Aura runs. */
export function RuntimeTile() {
  const [git, setGit] = useState<GitRuntimeStatusV1>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(true);
  const sequence = useRef(0);
  const load = useCallback(async (request: number) => {
    try {
      const result = await window.aura.v1.git.runtime();
      if (request !== sequence.current) return;
      if (result.ok) setGit(result.value);
      else setError(userMessage(result.error, 'Git 状态读取失败，请重试。'));
    } catch {
      if (request === sequence.current) setError('Git 检测未完成，请重试。');
    } finally {
      if (request === sequence.current) setBusy(false);
    }
  }, []);
  useEffect(() => {
    void load(++sequence.current);
    return () => {
      sequence.current += 1;
    };
  }, [load]);
  const install = async () => {
    const request = sequence.current;
    try {
      const result = await window.aura.v1.git.openInstallation();
      if (request === sequence.current && !result.ok)
        setError(userMessage(result.error, GIT_SITE_NOT_OPENED));
    } catch {
      if (request === sequence.current) setError(GIT_SITE_NOT_OPENED);
    }
  };
  const usable = git?.state === 'available';
  const version = git?.version?.replace(/^git version /u, '');
  return (
    <Tile
      name="运行环境"
      actions={
        <Stone
          busy={busy}
          label="重新检测"
          onClick={() => {
            setBusy(true);
            setError(undefined);
            void load(++sequence.current);
          }}
        >
          <AppIcon name="refresh" />
        </Stone>
      }
    >
      <StateRow name="Git" tone={git ? (usable ? 'ready' : 'warning') : 'idle'}>
        <span className="setting-value" role="status" title={git?.executable ?? undefined}>
          {git ? (usable ? version : [git.message, version].filter(Boolean).join(' · ')) : '检测中'}
        </span>
        {git && !usable ? (
          <Stone label="前往 Git 官网安装或升级" tip="去 Git 官网" onClick={() => void install()}>
            <ToolIcon name="external-link" size={16} />
          </Stone>
        ) : null}
      </StateRow>
      {git && !usable ? <p>{git.next_step}</p> : null}
      {error === undefined ? null : <p role="alert">{error}</p>}
      <StateRow name="PowerShell">
        <span className="setting-value" title={BUNDLED_POWERSHELL.architecture}>
          {BUNDLED_POWERSHELL.version} · 随 Aura 安装
        </span>
      </StateRow>
      <StateRow name="CMD">
        <span className="setting-value">Windows 自带</span>
      </StateRow>
    </Tile>
  );
}
