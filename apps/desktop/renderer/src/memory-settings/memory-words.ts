import { answerMissing, connectionCause, refusedAction } from '../agent-session/failure-text';
import { userMessage } from '../agent-session/user-message';

/**
 * What each memory action says when it did not go through: what did not happen, why, what did
 * not change, and what to do next.
 */

/** A memory request Core or Main refused, keeping its envelope so its code is not lost. */
export class MemoryRequestFailed extends Error {
  constructor(readonly failure: unknown) {
    const message =
      typeof failure === 'object' && failure !== null
        ? (failure as { message?: unknown }).message
        : undefined;
    super(typeof message === 'string' ? message : 'memory request failed');
  }
}

/** The envelope a failed request carried, or the error itself. */
export const failureOf = (cause: unknown): unknown =>
  cause instanceof MemoryRequestFailed ? cause.failure : cause;

export const codeOf = (failure: unknown): unknown =>
  typeof failure === 'object' && failure !== null
    ? (failure as { code?: unknown }).code
    : undefined;

/** What one failed memory action says. */
export type MemoryFailure = (cause: unknown) => string;

/** `what` did not happen: why, and `rest`; with `mayHave`, one whose answer did not come may have. */
const failed =
  (what: string, rest: string, mayHave?: string): MemoryFailure =>
  (cause) => {
    const error = failureOf(cause);
    if (mayHave !== undefined && answerMissing(error))
      return `没有等到 Aura Core 的答复（${connectionCause(error)}），${mayHave}；请刷新后核对。`;
    return refusedAction(error, what, rest);
  };

/** Main does these itself, and its own sentence already says what happened and what to do. */
const mainAction =
  (what: string, rest: string): MemoryFailure =>
  (cause) => {
    const error = failureOf(cause);
    return userMessage(error, '') || refusedAction(error, what, rest);
  };

export const MEMORY_FAILURE = {
  saveSettings: failed(
    '记忆设置没有保存',
    '仍按原来的设置运行；请稍后重试。',
    '记忆设置可能已经保存',
  ),
  installModel: failed('本地模型安装未开始', '请检查模型状态后重试。', '下载可能已经开始'),
  cancelModel: failed('下载取消未确认', '请刷新本地模型状态后重试。', '下载可能已经取消'),
  retrySemantic: failed('语义关联重试未完成', '暂用字面检索，请检查模型状态后重试。'),
  uninstallModel: failed('本地模型卸载未完成', '请检查模型状态后重试。', '模型可能已经卸载'),
  rebuildVectors: failed(
    '向量重建未确认',
    '请查看所选 Vault 的覆盖状态后重试。',
    '重建可能已经开始',
  ),
  openDirectory: mainAction('记忆目录没有打开', '请检查目录是否还在，稍后重试。'),
  export: mainAction('Vault 没有导出', '请稍后重试。'),
  validate: failed('校验没有完成', '记忆内容没有改变；请稍后重试。'),
  preview: failed('修复预览没有生成', '记忆内容没有改变；请稍后重试。'),
  rebuild: failed('索引没有重建', '记忆内容没有改变；请稍后重试。', '索引可能已经开始重建'),
  apply: failed('修复没有应用', '记忆文件没有改变；请重新预览后再应用。', '修复可能已经应用'),
} as const satisfies Record<string, MemoryFailure>;

/** What the index recorded about a file it could not take in. */
const INVALID_FILES = new Map([
  ['unsafe, missing or unreadable file', '文件不在、读不了，或不是普通文件'],
  ['invalid UTF-8, frontmatter or scope', '不是 UTF-8 文本，或属性、范围不对'],
]);

export const invalidFileText = (reason: string) => INVALID_FILES.get(reason) ?? reason;

const RECALL_FAILURES = new Map([
  ['memory.recall_busy', '索引正忙，请稍后重试。'],
  ['memory.recall_rebuilding', '索引正在重建，完成后请重试。'],
  ['memory.recall_index_not_ready', '索引尚未就绪，请在此处重建索引后重试。'],
  ['memory.recall_read_failed', '读取记忆失败，请检查 Vault 目录和文件权限后重试。'],
  ['memory.recall_changed', '召回时记忆文件发生变化，请稍后重试。'],
  ['memory.embedding_not_installed', '这个 Vault 暂用字面检索。请在语义关联设置中安装本地模型。'],
  [
    'memory.embedding_runtime_modified',
    '本地模型文件发生了变化，这个 Vault 暂用字面检索。请重新安装本地模型。',
  ],
  [
    'memory.embedding_manifest_invalid',
    '本地模型清单不可用，这个 Vault 暂用字面检索。请检查 Aura 版本后重试。',
  ],
  [
    'memory.embedding_load_failed',
    '本地模型未能加载或运行，这个 Vault 暂用字面检索。Aura 会在下次召回时重试。',
  ],
  [
    'memory.embedding_worker_unverified',
    '本地推理组件未通过发布校验，这个 Vault 暂用字面检索。请修复或重新安装 Aura。',
  ],
  [
    'memory.embedding_crt_missing',
    '本地推理缺少随 Aura 发布的 VC++ 运行库，暂用字面检索。请修复或重新安装 Aura 后重试。',
  ],
  [
    'memory.embedding_crt_unverified',
    '本地推理所需的 VC++ 运行库未通过发布校验，暂用字面检索。请修复或重新安装 Aura 后重试。',
  ],
  [
    'memory.embedding_crt_load_failed',
    '本地推理未能加载随 Aura 发布的 VC++ 运行库，暂用字面检索。请修复或重新安装 Aura 后重试。',
  ],
  [
    'memory.embedding_avx2_required',
    '此处理器没有 AVX2，本地语义暂用字面检索。可以在语义关联里改用在线接口。',
  ],
  [
    'memory.embedding_warmup_timeout',
    '本地模型预热超时，这个 Vault 暂用字面检索。Aura 会在下次召回时重试。',
  ],
  [
    'memory.embedding_uncalibrated',
    '所选在线嵌入模型尚未标定，这个 Vault 暂用字面检索。请选择已标定的嵌入模型。',
  ],
  ['memory.embedding_timeout', '嵌入计算超时，这个 Vault 暂用字面检索。Aura 会在下次召回时重试。'],
  [
    'memory.embedding_online_failed',
    '在线嵌入请求失败，这个 Vault 暂用字面检索。请检查所选模型的连接。',
  ],
  [
    'memory.embedding_invalid_response',
    '嵌入响应与所选模型不匹配，这个 Vault 暂用字面检索。请检查模型和维度。',
  ],
  [
    'memory.embedding_index_pending',
    '这个 Vault 正在准备本地推理或补算向量。预热期间及尚未覆盖的内容暂用字面检索。',
  ],
  [
    'memory.embedding_cache_failed',
    '这个 Vault 的向量缓存读取失败，暂用字面检索。请重建向量后重试。',
  ],
  [
    'memory.embedding_credentials_withheld',
    '这个 Vault 有内容疑似含凭据，相关文本未发送。请检查记忆或本次输入。',
  ],
  [
    'memory.embedding_input_limit',
    '这个 Vault 有文本超过嵌入模型的输入限制，相关内容使用字面检索。',
  ],
  [
    'memory.embedding_selection_changed',
    '所选在线嵌入模型发生了变化，这个 Vault 暂用字面检索。请重新选择模型。',
  ],
]);

const WARMING = new Set(['memory.embedding_index_pending', 'memory.embedding_warmup_timeout']);
/** The local model was still starting or catching up: nothing failed, and the next recall has it. */
export const recallWarming = (code: string): boolean => WARMING.has(code);

export const recallFailureText = (code: string): string =>
  RECALL_FAILURES.get(code) ?? '辅助召回未完成，请稍后重试。';

const NOTE_FIELDS = new Map([
  ['schema_version', '格式版本'],
  ['id', '记忆 ID'],
  ['scope', '范围'],
  ['category', '类别'],
  ['status', '状态'],
  ['confidence', '可信度'],
  ['importance', '重要性'],
  ['recall_weight', '召回权重'],
  ['created_at', '创建时间'],
  ['updated_at', '修改时间'],
  ['last_confirmed_at', '确认时间'],
  ['source_sessions', '来源会话'],
  ['source_events', '来源事件'],
  ['tags', '标签'],
  ['related_ids', '关联记忆'],
  ['supersedes_ids', '所取代的记忆'],
  ['conflicts_with_ids', '冲突记忆'],
]);
export const noteFieldLabel = (field: string): string => NOTE_FIELDS.get(field) ?? field;
