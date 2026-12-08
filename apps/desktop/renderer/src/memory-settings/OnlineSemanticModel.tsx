import type { MemoryOnlineEmbeddingChoice } from '@aura/contracts/generated';
import { ValueRow } from '../ui/SettingRow';

const MATCH: Record<MemoryOnlineEmbeddingChoice['catalog_match'], string> = {
  matched: '目录已匹配',
  unmatched: '目录未匹配',
  ambiguous: '目录匹配结果不唯一',
};

export function OnlineSemanticModel({
  models,
  loading,
  selected,
  dimensions,
  busy,
  select,
  changeDimensions,
}: {
  models: readonly MemoryOnlineEmbeddingChoice[];
  loading: boolean;
  selected: MemoryOnlineEmbeddingChoice | undefined;
  dimensions: string;
  busy: boolean;
  select: (profileId: string) => void;
  changeDimensions: (value: string) => void;
}) {
  if (!models.length)
    return loading ? null : (
      <p className="memory-hint">没有可选的嵌入模型，请先在模型设置里添加。</p>
    );
  const calibrated = selected?.calibrated_dimensions.includes(Number(dimensions));
  return (
    <section className="memory-model" aria-label="在线模型">
      <ValueRow name="嵌入模型">
        <select
          aria-label="嵌入模型"
          className="small-field"
          value={selected?.profile_id ?? ''}
          disabled={busy}
          onChange={(event) => select(event.target.value)}
        >
          <option value="">请选择</option>
          {models.map((model) => (
            <option key={model.profile_id} value={model.profile_id}>
              {model.provider} · {model.model}
              {model.calibrated_dimensions.length
                ? ` · ${model.calibrated_dimensions.map((size) => `${size} 维`).join('、')}`
                : ' · 未标定'}
            </option>
          ))}
        </select>
      </ValueRow>
      {selected ? (
        <ValueRow name="向量维度" hint="按提供商的模型说明填写">
          <span
            className="setting-value"
            role="status"
            title={MATCH[selected.catalog_match]}
            data-tone={calibrated ? undefined : 'warning'}
          >
            {calibrated ? '已标定' : '未标定，只用字面检索'}
          </span>
          <input
            aria-label="向量维度"
            className="small-field is-number"
            type="number"
            min={1}
            max={4096}
            step={1}
            value={dimensions}
            disabled={busy}
            onChange={(event) => changeDimensions(event.target.value)}
          />
        </ValueRow>
      ) : null}
      {/* Who receives the text has to be read before the model is turned on. */}
      <p className="memory-model-recipient">
        笔记正文和查询文字会发给{selected ? <b>{selected.provider}</b> : '所选的提供商'}
        {selected ? <code>{selected.endpoint}</code> : null}
      </p>
    </section>
  );
}
