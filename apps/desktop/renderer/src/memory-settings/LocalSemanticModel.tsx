import { useState } from 'react';
import type {
  MemoryLocalEmbeddingChoice,
  MemoryLocalEmbeddingStatus,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { Ask, Wipe } from '../ui/Wipe';
import { localInstallBusy } from './useSemanticView';
import { recallFailureText } from './memory-words';

const STATUS: Record<MemoryLocalEmbeddingStatus['state'], string> = {
  not_installed: '未安装',
  downloading: '下载中',
  verifying: '校验中',
  installed: '已安装',
  loading: '加载中',
  ready: '就绪',
  failed: '失败',
  cancelled: '已取消',
  needs_reinstall: '需重装',
};

/** As Windows counts them, so the sizes agree with what Explorer and Task Manager show. */
const mb = (bytes: number) => Math.round(bytes / 1048576);

const RUNTIME_ERRORS = new Map([
  ['memory.embedding_load_failed', '本地模型加载失败，暂用字面检索。请立即重试或重新安装。'],
  ['memory.embedding_warmup_timeout', '本地模型预热超时，暂用字面检索。请立即重试。'],
]);

function issueText(issue: string, installed: boolean): string {
  const impact = installed ? '本次安装未替换已有文件。' : '本地语义暂用字面检索。';
  switch (issue) {
    case 'memory.embedding_download_failed':
      return `下载中断或服务器不可达。${impact}请检查网络后重试下载。`;
    case 'memory.embedding_install_integrity':
      return `下载文件未通过完整性或签名校验。${impact}请重新安装。`;
    default:
      return RUNTIME_ERRORS.get(issue) ?? recallFailureText(issue);
  }
}

/** A long catalogue title as a name, its weights and whether it knows many languages. */
function named(title: string) {
  const [, whole = title, weights] = /^(.*?)(?:\s*\(([^)]+)\))?$/u.exec(title) ?? [];
  return {
    name: whole.replace(/^Paraphrase Multilingual /u, ''),
    weights,
    many: /multilingual/iu.test(whole),
  };
}

/** The squares of the model's mark, by how much ink each holds. */
const MARK = [1, 0.35, 0.6, 0.15, 0.25, 0.8, 0.45, 0.7, 0.55, 0.2, 1, 0.3, 0.75, 0.5, 0.15, 0.9];

export function LocalSemanticModel({
  model,
  loading,
  status,
  error,
  busy,
  enabled,
  onInstall,
  onCancel,
  onRetry,
  onUninstall,
}: {
  model: MemoryLocalEmbeddingChoice | undefined;
  loading: boolean;
  status: MemoryLocalEmbeddingStatus | undefined;
  error: string | undefined;
  busy: boolean;
  enabled: boolean;
  onInstall: (modelId: string) => void;
  onCancel: () => void;
  onRetry: () => void;
  onUninstall: () => Promise<boolean>;
}) {
  const [asking, setAsking] = useState(false);
  const transferring = localInstallBusy(status?.state);
  const installed = status?.has_installation ?? false;
  const unsupported = status?.issue === 'memory.embedding_avx2_required';
  const retry =
    enabled &&
    status?.state === 'failed' &&
    installed &&
    !unsupported &&
    status.issue !== 'memory.embedding_download_failed' &&
    status.issue !== 'memory.embedding_install_integrity';
  if (!model) return loading ? null : <p className="memory-hint">当前版本没有可安装的本地模型。</p>;
  const { name, weights, many } = named(model.title);
  const share =
    transferring && status?.total_bytes ? status.received_bytes / status.total_bytes : 0;
  const licences = new Map<string, string[]>();
  for (const file of model.files)
    licences.set(file.license, [...(licences.get(file.license) ?? []), file.name]);
  const install = installed
    ? '重新安装本地模型'
    : status?.state === 'failed'
      ? '重试下载'
      : '安装本地模型';
  return (
    <section className="memory-model" aria-label="本地模型">
      <div className="memory-model-head">
        <i className="memory-model-mark" aria-hidden="true">
          {MARK.map((ink, k) => (
            <b key={k} style={{ opacity: ink }} />
          ))}
        </i>
        <div>
          <strong title={model.title}>{name}</strong>
          <span>
            {weights ? <em>{weights}</em> : null}
            {many ? '多语言' : null}
          </span>
        </div>
        {status ? (
          <span
            className="memory-model-state"
            data-state={status.state === 'failed' ? 'failed' : installed ? 'on' : undefined}
            role="status"
          >
            {status.state === 'downloading'
              ? `${Math.floor(share * 100)}%`
              : (STATUS[status.state] ?? '')}
          </span>
        ) : null}
      </div>
      <dl className="memory-figures">
        {(
          [
            ['下载', model.bytes, '含 ONNX Runtime 安装包'],
            ['磁盘', model.installed_bytes, '安装后占用'],
            ['内存', model.memory.loaded_bytes, '加载后占用'],
            ['峰值', model.memory.peak_bytes, '内存占用的最高值'],
          ] as const
        ).map(([label, bytes, about]) => (
          <div key={label} title={about}>
            <dt>{label}</dt>
            <dd>{mb(bytes)} MB</dd>
          </div>
        ))}
      </dl>
      {error ? <p role="alert">{error}</p> : null}
      {status?.issue && status.state !== 'cancelled' ? (
        <p role="alert">
          {status.issue_file ? <strong>{status.issue_file}。 </strong> : null}
          {issueText(status.issue, installed)}
        </p>
      ) : null}
      <Wipe
        over={asking && installed}
        other={
          <Ask
            busy={busy}
            question="卸载模型和运行库？笔记不受影响"
            yes="确认卸载"
            onNo={() => setAsking(false)}
            onYes={() =>
              void onUninstall().then((done) => {
                if (done) setAsking(false);
              })
            }
          />
        }
      >
        <div className="memory-model-foot">
          <span
            className="setting-value is-wide"
            title={[...licences]
              .map(([licence, files]) => `${files.join('、')}：${licence}`)
              .join('\n')}
          >
            {transferring && status
              ? `${mb(status.received_bytes)} / ${mb(status.total_bytes)} MB`
              : `许可证 ${[...licences.keys()].join(' · ')}`}
          </span>
          {transferring ? (
            <Stone label="取消下载" disabled={busy} onClick={onCancel}>
              <AppIcon name="close" />
            </Stone>
          ) : (
            <>
              {retry ? (
                <Stone label="立即重试" tone="ink" disabled={busy} onClick={onRetry}>
                  <AppIcon name="refresh" />
                </Stone>
              ) : null}
              <Stone
                label={install}
                tip={installed ? '重新安装' : status?.state === 'failed' ? '重试下载' : '安装'}
                tone={installed ? undefined : 'ink'}
                disabled={busy || !status || unsupported}
                onClick={() => onInstall(model.id)}
              >
                <AppIcon name="arrow-down" />
              </Stone>
              {installed ? (
                <Stone
                  label="卸载本地模型"
                  tip="卸载"
                  tone="danger"
                  disabled={busy}
                  onClick={() => setAsking(true)}
                >
                  <ToolIcon name="trash" size={16} />
                </Stone>
              ) : null}
            </>
          )}
        </div>
      </Wipe>
      {transferring && status ? (
        <span
          className="memory-model-load"
          role="progressbar"
          aria-label="本地模型下载进度"
          aria-valuemax={status.total_bytes}
          aria-valuenow={status.received_bytes}
          style={{ transform: `scaleX(${share})` }}
        />
      ) : null}
    </section>
  );
}
