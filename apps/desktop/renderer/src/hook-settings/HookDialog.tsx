import { useEffect, useState } from 'react';
import type { HookEntryView, HookPreview } from '@aura/contracts/generated';
import { userMessage } from '../agent-session/user-message';
import { AppIcon } from '../app-icons';
import { bytesLabel } from '../skill-settings/skill-labels';
import { ToolIcon } from '../tool-icon';
import { Facts } from '../ui/Mark';
import type { Notice } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { Ask } from '../ui/Wipe';
import { HookInvocations } from './HookInvocations';
import {
  folderName,
  hookCommandLabel,
  hookEventLabel,
  hookKindLabel,
  hookStateLabel,
  hookToolsLabel,
  shortFingerprint,
} from './hook-labels';

const UNREAD = '没有读到这个 Hook；请确认它的文件夹还在后重试。';

type Read = { preview: HookPreview } | { problem: string };

/**
 * One Hook, listed or about to be added: what runs, when and from which files, and trusting it.
 * A plugin's Hook is trusted and removed with its plugin, so it shows only what it is.
 */
export function HookDialog({
  path,
  entry,
  busy,
  said,
  onTrust,
  onUntrust,
  onRemove,
  onClose,
}: {
  path: string;
  /** Missing while the folder is being added. */
  entry: HookEntryView | undefined;
  busy: boolean;
  said: Notice | undefined;
  onTrust: (preview: HookPreview) => void;
  onUntrust: () => void;
  onRemove: () => void;
  onClose: () => void;
}) {
  const plugin = entry?.plugin ?? undefined;
  const [read, setRead] = useState<Read>();
  const [asking, setAsking] = useState(false);
  const [history, setHistory] = useState(false);
  const fingerprint = entry?.fingerprint;
  useEffect(() => {
    if (plugin) return;
    let live = true;
    const show = (next: Read) => {
      if (live) setRead(next);
    };
    void window.aura.v1.previewHook({ path }).then(
      (result) =>
        show(
          result.ok ? { preview: result.value } : { problem: userMessage(result.error, UNREAD) },
        ),
      (reason: unknown) => show({ problem: userMessage(reason, UNREAD) }),
    );
    return () => {
      live = false;
    };
  }, [path, plugin, fingerprint]);
  const preview = read && 'preview' in read ? read.preview : undefined;
  const definition = preview?.definition ?? entry?.definition ?? undefined;
  const name = definition?.name ?? folderName(path);
  const problems = preview?.problems ?? entry?.problems ?? [];
  // A trusted Hook is trusted again only when its files are no longer the ones trusted.
  const trustable =
    preview?.definition != null &&
    preview.fingerprint != null &&
    preview.problems.length === 0 &&
    preview.fingerprint !== entry?.trusted_fingerprint;
  return (
    <SmallDialog
      named
      title={name}
      said={said}
      actions={
        entry ? (
          <>
            <Stone
              aria-expanded={history}
              label="最近调用"
              side="below"
              onClick={() => setHistory(!history)}
            >
              <AppIcon name="activity" />
            </Stone>
            {entry.trusted_fingerprint && !plugin ? (
              <Stone disabled={busy} label="撤销信任" side="below" onClick={onUntrust}>
                <ToolIcon name="circle-slash" size={16} />
              </Stone>
            ) : null}
            {plugin ? null : (
              <Stone
                disabled={busy}
                label={`移除 ${name}`}
                side="below"
                tip="移除"
                tone="danger"
                onClick={() => setAsking(true)}
              >
                <ToolIcon name="trash" size={16} />
              </Stone>
            )}
          </>
        ) : null
      }
      ask={
        <Ask
          busy={busy}
          question={`从列表移除 ${name}？不会删除它的文件夹`}
          yes="移除"
          onNo={() => setAsking(false)}
          onYes={() => {
            setAsking(false);
            onRemove();
          }}
        />
      }
      asking={asking}
      onClose={onClose}
    >
      {definition?.description ? <p>{definition.description}</p> : null}
      {read && 'problem' in read ? <p role="alert">{read.problem}</p> : null}
      {problems.length ? <p role="alert">{problems.join('；')}</p> : null}
      <Facts
        facts={[
          ['状态', entry ? hookStateLabel(entry.state) : undefined],
          ['版本', definition?.version],
          ['类型', definition && hookKindLabel(definition)],
          ['运行', definition && hookCommandLabel(definition)],
          ['事件', definition?.events.map(hookEventLabel).join('、')],
          ['工具', definition && hookToolsLabel(definition)],
          ['超时', definition && `${definition.timeout_ms / 1000} 秒`],
          [
            '指纹',
            preview?.fingerprint ? (
              <code title={preview.fingerprint}>{shortFingerprint(preview.fingerprint)}</code>
            ) : undefined,
          ],
          ['位置', <code key="path">{path}</code>],
        ]}
      />
      {preview?.files.length ? (
        <details className="file-list">
          <summary>包内文件 {preview.files.length}</summary>
          <ul>
            {preview.files.map((file) => (
              <li key={file.path}>
                <code>{file.path}</code>
                <span>{bytesLabel(file.bytes)}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {trustable && preview ? (
        <div className="trust-line" role="note">
          <p>Hook 以你的身份运行，能读写你能读写的文件；只信任你了解的 Hook。</p>
          <button
            type="button"
            className="button is-primary"
            disabled={busy}
            onClick={() => onTrust(preview)}
          >
            {entry ? '重新信任' : '信任并启用'}
          </button>
        </div>
      ) : null}
      {history && entry ? <HookInvocations name={name} path={path} /> : null}
    </SmallDialog>
  );
}

const FORMAT = `schema_version = 1
name = "guard"
version = "1.0.0"
description = "阻止写入 .env"
kind = "user"            # security：失败时阻止
events = ["tool.before_call"]
timeout_ms = 10000
[command]
executable = "bin/guard.exe"   # 或 powershell_script = "guard.ps1"
[match]
tools = ["fs.write", "fs.patch"]`;

/** What a Hook's folder holds. */
export function HookFormatDialog({ onClose }: { onClose: () => void }) {
  return (
    <SmallDialog title="Hook 包格式" onClose={onClose}>
      <pre className="code-block">{FORMAT}</pre>
      <p>根目录放 hook.toml，程序或脚本放在包内。</p>
      <p>
        Aura 从标准输入发一个 JSON 调用信封，Hook 在标准输出回一个 JSON：decision 为
        continue、transform 或 block（block 时写 reason）。
      </p>
    </SmallDialog>
  );
}
