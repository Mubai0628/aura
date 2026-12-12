import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { defaults, DEEPSEEK_ASR, type SpeechPreferences } from '../../../shared/speech';
import { AppIcon } from '../app-icons';
import { useSpeechPreferences } from './useSpeechPreferences';
import { Tile } from '../ui/SettingsPage';
import { SwitchRow, ValueRow } from '../ui/SettingRow';
import { Segmented } from '../ui/Segmented';
import './speech.css';

const modes = {
  release: '识别结束即释放模型内存，下次重新加载。',
  balanced: '保留 1 分钟，适合连续补充消息。',
  warm: '保留 5 分钟，连续输入响应更快，占用更多内存。',
};

export function SpeechTile() {
  const [installing, setInstalling] = useState(false);
  const [note, setNote] = useState<string>();
  const api = window.aura?.v1.speech;
  const { status, form: draft, update, error, setError, save, refresh } = useSpeechPreferences(api);
  const key = draft.key ?? '';
  const [clear, setClear] = useState(false);
  const cancelled = useRef(false);
  const options = useRef<HTMLDivElement>(null);
  const previousHeight = useRef<number>(0);
  useLayoutEffect(() => {
    const node = options.current;
    const from = previousHeight.current;
    previousHeight.current = 0;
    if (
      !node ||
      !from ||
      !node.animate ||
      window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
    )
      return;
    const to = node.offsetHeight;
    if (from === to) return;
    const animation = node.animate(
      [
        { height: from + 'px', overflow: 'clip' },
        { height: to + 'px', overflow: 'clip' },
      ],
      { duration: 200, easing: 'cubic-bezier(0.22,1,0.36,1)' },
    );
    return () => animation.cancel();
  }, [draft.provider, draft.service]);
  const downloading = installing || status?.downloading != null;
  useEffect(() => {
    if (!api || !downloading) return;
    let active = true;
    const timer = window.setInterval(() => {
      void api.status().then((result) => {
        if (active && result.ok) refresh(result.value);
      });
    }, 750);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [api, downloading, refresh]);
  if (!api) return null;
  const edit = (value: Partial<SpeechPreferences>, commit = true) => {
    if (
      (value.provider && value.provider !== draft.provider) ||
      (value.service && value.service !== draft.service)
    )
      previousHeight.current = options.current?.getBoundingClientRect().height ?? 0;
    const switching = value.service !== undefined || value.provider !== undefined;
    if (switching) setClear(false);
    update(
      {
        ...value,
        ...(switching
          ? {
              key: '',
              clearKey: false,
              endpoint: status?.endpoint ?? '',
              model: status?.model ?? defaults.model,
            }
          : {}),
      },
      commit,
    );
    setNote(undefined);
    setError(undefined);
  };
  const install = async () => {
    setError(undefined);
    setNote(undefined);
    cancelled.current = false;
    setInstalling(true);
    const result = await api.install();
    setInstalling(false);
    if (result.ok) {
      refresh(result.value);
      setNote('模型已校验，可离线识别。');
    } else if (!cancelled.current) setError(result.message);
  };
  const cancel = async () => {
    cancelled.current = true;
    const reply = await api.cancelInstall();
    if (reply.ok) refresh(reply.value);
    else setError(reply.message);
  };
  const disabled = !status;
  const deep = draft.service === 'deepseek';
  const stored = deep ? status?.hasDeepSeekKey : status?.hasKey;
  const fromEnvironment = deep && status?.deepSeekEnvironment && (!stored || clear) && !key.trim();
  return (
    <Tile name="语音输入" className="speech-settings">
      <ValueRow name="识别方式">
        <Segmented
          label="识别方式"
          disabled={disabled}
          options={
            [
              ['local', '本地'],
              ['online', '在线'],
            ] as const
          }
          value={draft.provider}
          onChange={(provider) => edit({ provider })}
        />
      </ValueRow>
      <div ref={options} className="speech-choices">
        {draft.provider === 'local' ? (
          <>
            <div className="speech-model">
              <strong>SenseVoice Small · INT8</strong>
              <p>中英混说 · CPU 单线程 · 约 229 MiB</p>
              <p>录音留在本机。仅下载模型时连接 Hugging Face。</p>
              {downloading ? (
                <div className="speech-bar">
                  <progress aria-label="下载模型" max={1} value={status?.downloading ?? 0} />
                  <button
                    className="icon-button speech-cancel-download"
                    type="button"
                    onClick={() => void cancel()}
                    aria-label="取消下载"
                    title="取消下载"
                  >
                    <AppIcon name="close" />
                  </button>
                </div>
              ) : status?.installed ? (
                <p>已安装 · 校验通过</p>
              ) : (
                <button
                  disabled={disabled}
                  type="button"
                  className="button"
                  onClick={() => void install()}
                >
                  下载本地模型
                </button>
              )}
            </div>
            <ValueRow name="内存策略">
              <Segmented
                label="内存策略"
                disabled={disabled}
                options={
                  [
                    ['release', '节省'],
                    ['balanced', '均衡'],
                    ['warm', '常用'],
                  ] as const
                }
                value={draft.idle}
                onChange={(idle) => edit({ idle })}
              />
            </ValueRow>
            <p>{modes[draft.idle]}</p>
          </>
        ) : (
          <div className="speech-service">
            <ValueRow name="转写服务">
              <Segmented
                label="转写服务"
                disabled={disabled}
                value={draft.service ?? 'openai'}
                options={
                  [
                    ['openai', 'OpenAI 兼容'],
                    ['deepseek', 'DeepSeek'],
                  ] as const
                }
                onChange={(service) => {
                  if (service === draft.service) return;
                  edit({ service });
                }}
              />
            </ValueRow>

            {deep ? (
              <>
                <p>
                  录音时分段发送至 {new URL(DEEPSEEK_ASR).host}，最长 120 秒。取消会停止后续上传。
                </p>
                {fromEnvironment ? <p>已检测到本机 DEEPSEEK_API_KEY，留空即可使用。</p> : null}
              </>
            ) : (
              <>
                <p>录音时分段发送至下方服务，取消会停止后续上传。</p>
                <label>
                  转写地址
                  <input
                    type="url"
                    placeholder="https://…/v1/audio/transcriptions"
                    disabled={disabled}
                    value={draft.endpoint}
                    onBlur={() => void save()}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') e.currentTarget.blur();
                    }}
                    onChange={(e) => edit({ endpoint: e.target.value }, false)}
                  />
                </label>
                <label>
                  模型
                  <input
                    disabled={disabled}
                    value={draft.model}
                    onBlur={() => void save()}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') e.currentTarget.blur();
                    }}
                    onChange={(e) => edit({ model: e.target.value }, false)}
                  />
                </label>
              </>
            )}
            <label>
              API 密钥
              <input
                type="password"
                autoComplete="new-password"
                onBlur={() => void save()}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') e.currentTarget.blur();
                }}
                disabled={disabled}
                value={key}
                placeholder={
                  fromEnvironment
                    ? '使用本机环境变量'
                    : stored
                      ? '已加密保存，留空保留'
                      : deep
                        ? '填写 DeepSeek 密钥'
                        : '按服务要求填写'
                }
                onChange={(e) => {
                  setClear(false);
                  update({ key: e.target.value, clearKey: false }, false);
                  setNote(undefined);
                }}
              />
            </label>
            {stored ? (
              <label>
                <input
                  type="checkbox"
                  checked={clear}
                  onChange={(e) => {
                    setClear(e.target.checked);
                    setNote(undefined);
                  }}
                />{' '}
                清除旧密钥
              </label>
            ) : null}
            {clear ? (
              <button
                type="button"
                className="button"
                onClick={() => {
                  setClear(false);
                  update({ key: '', clearKey: true });
                }}
              >
                确认清除密钥
              </button>
            ) : null}
          </div>
        )}
      </div>
      <SwitchRow
        name="轻度整理口语"
        hint="尝试去掉独立的语气词和重复短句，可在草稿里恢复原文。"
        checked={draft.clean}
        disabled={disabled}
        onChange={(clean) => edit({ clean })}
      />
      {note ? <p role="status">{note}</p> : null}
      {error ? <p role="alert">{error}</p> : null}
    </Tile>
  );
}
