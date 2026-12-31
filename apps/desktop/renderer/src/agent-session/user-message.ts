/** Technical diagnostics remain in the journal; product copy explains the next action. */
const messages: Record<string, string> = {
  // Main's own answers when Core was not ready or a request was never sent; a request Core did not
  // answer is said by `unanswered` below.
  'ipc.core_not_ready':
    'Aura Core 还没有就绪（正在启动或恢复），这次操作没有发出，什么都没改；就绪后再试。',
  'ipc.local_overload': '同时进行的操作太多，这次没有发出，什么都没改；请稍后重试。',
  'ipc.request_not_sent':
    '这次操作没有发出（与 Aura Core 的连接还没准备好），什么都没改；请稍后重试。',
  'core.tool_policy.config_unavailable':
    '工具设置需要恢复，暂不能开始新的工具调用。请到设置中查看恢复选项。',
  'core.security_authority.config_unavailable':
    '权限设置或其依赖需要恢复，暂不能开始需要授权的新操作。请到设置中查看恢复选项。',
  'core.model_authority.config_unavailable':
    '模型配置或其依赖需要恢复，暂不能开始新的模型调用。请到设置中查看恢复选项。',
  'core.config_recovery.unresolved':
    '尚有待确认的恢复记录，相关新操作已暂停。请到设置中检查当前恢复状态。',
  // A model service that
  // could not be reached or did not answer, what that means for the task, and what to do next.
  model_transport_connect_timeout:
    '连接模型服务超时，已重试 2 次仍没有连上，可能是网络或代理暂时不通。任务已暂停，过程输出仍可阅读；网络恢复后在输入框发“继续”即可接着做。',
  model_transport_firstevent_timeout:
    '模型很久没有开始回答，已重试 2 次。可能是服务繁忙，或思考程度较高、准备时间较长。任务已暂停；稍后在输入框发“继续”即可接着做，也可以在端点设置里调长 First Event Timeout。',
  model_transport_streamidle_timeout:
    '模型的回答中途停顿太久，连接已断开。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做。',
  model_transport_total_timeout:
    '这一步超过了端点设置的总时长上限。任务已暂停；在输入框发“继续”即可接着做，也可以在端点设置里调长总时长。',
  model_transport_failed:
    '连接模型服务失败，已重试仍没有成功，可能是网络或代理暂时不通。任务已暂停，过程输出仍可阅读；网络恢复后在输入框发“继续”即可接着做。',
  // What the model service did, and what to do next. A provider's own codes are
  // matched in Core's failure text ("agent.provider_failed: <code> (…)"): a bare `request_timeout`
  // is also Main's own "no reply in time" for any command.
  provider_sse_invalid:
    '模型服务返回的数据无法解析，这一步没有完成。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做。',
  'agent.transport_interrupted':
    '与模型服务的连接中途断开，无法确认这一步是否完成，所以没有自动重发。任务已暂停；在输入框发“继续”即可接着做。',
  model_reasoning_loop:
    '模型在思考中反复回到同一段内容，没有开始回答；已自动重新问了 2 次，仍然如此，任务已暂停。过程输出仍可阅读；可以在输入框发“继续”再试，或换一个思考档位或模型。',
  model_leaked_tool_markup:
    '模型把工具调用的内部标记写进了回复正文，没有正常发起工具调用；已自动重新问了 2 次，仍然如此，任务已暂停。过程输出仍可阅读；可以在输入框发“继续”再试，或换一个模型或连接。',
  'context.compaction_failed':
    '压缩较早的对话没有成功，这一步没有完成。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做。',
  'agent.execution_interrupted':
    '这一步执行时出了意外的错误，任务已暂停，错误代码记在 Core 日志里。过程输出仍可阅读；在输入框发“继续”即可接着做。',
  'provider_failed: context_length_exceeded':
    '模型服务商拒绝了这次请求，因为输入超出了它的上下文窗口。任务已暂停；请检查模型窗口设置，或换用窗口更大的模型后，在输入框发“继续”。',
  'provider_failed: rate_limit_exceeded':
    '模型服务限流（请求太频繁或额度不足），已重试仍未成功。任务已暂停；稍后在输入框发“继续”即可接着做。',
  // Such a step is asked again
  // automatically, twice at most in a row; what is shown is the third failure.
  'provider_failed: request_timeout':
    '模型服务中途停止了这一步的回答（服务端或其代理超时），已自动重试 2 次仍未成功。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做。',
  'provider_failed: server_is_overloaded':
    '模型服务繁忙（服务端过载），已自动重试 2 次仍未成功。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做。',
  'provider_failed: overloaded_error':
    '模型服务繁忙（服务端过载），已自动重试 2 次仍未成功。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做。',
  'provider_failed: service_unavailable':
    '模型服务暂时不可用，已自动重试 2 次仍未成功。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做。',
  'provider_failed: internal_server_error':
    '模型服务的服务端出错（可能是它的网关或代理暂时不通），已重试仍未成功。任务已暂停；稍后在输入框发“继续”即可接着做。',
  // A setting of the user's own account at the Provider: no retry can pass it. These come
  // before the kinds below, which they share.
  'provider_failed: provider_account_region':
    '模型服务拒绝了这一步：这个模型要求在服务商的账号设置里开放对应的区域（例如 OpenCode 工作区 Privacy 设置里的 Global）。这要在服务商那边改，重试不会成功，所以没有自动重试。任务已暂停；改好后在输入框发“继续”即可接着做，也可以换一个模型。',
  'provider_failed: provider_account_data_policy':
    '模型服务拒绝了这一步：这个模型的服务节点会拿请求数据训练或保留数据，服务商账号的隐私设置没有允许（例如 OpenCode 的“允许会拿请求数据训练的付费节点”）。这要在服务商那边改，重试不会成功，所以没有自动重试。任务已暂停；改好后在输入框发“继续”即可接着做，也可以换一个模型。',
  'provider_failed: provider_client_not_allowed':
    '这个套餐只允许它名单上的客户端使用，拒绝了 Aura。Aura 只用自己的名字连接，不会冒充别的工具，重试也不会成功，所以没有自动重试。任务已暂停；可以试这家服务商其他协议的连接，或改用普通 API（按量计费的密钥），或换一个模型，然后在输入框发“继续”接着做。',
  // A Provider's own code without a sentence of its own that says more than its kind; a stream
  // that reported it is filed as a protocol failure, so these come before the kinds below.
  'provider_failed: rate_limit_error':
    '模型服务限流（请求太频繁），已重试仍未成功。任务已暂停，过程输出仍可阅读；稍等一会儿在输入框发“继续”即可接着做，也可以换一个模型。',
  'provider_failed: too_many_requests':
    '模型服务限流（请求太频繁），已重试仍未成功。任务已暂停，过程输出仍可阅读；稍等一会儿在输入框发“继续”即可接着做，也可以换一个模型。',
  'provider_failed: server_error (RateLimit, ':
    '模型服务当前繁忙（过载或限流，HTTP 429），已自动重试仍未恢复。任务已暂停，过程输出仍可阅读；稍等一会儿在输入框发“继续”即可接着做，也可以换一个模型。',
  'provider_failed: server_error':
    '模型服务的服务端出错，已重试仍未成功，可能是服务商或它的网关暂时故障。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做，也可以换一个模型或连接。',
  'provider_failed: api_error':
    '模型服务的服务端出错，已重试仍未成功，可能是服务商或它的网关暂时故障。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做，也可以换一个模型或连接。',
  'provider_failed: bad_gateway':
    '模型服务的服务端出错，已重试仍未成功，可能是服务商或它的网关暂时故障。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做，也可以换一个模型或连接。',
  'provider_failed: upstream_error':
    '模型服务的服务端出错，已重试仍未成功，可能是服务商或它的网关暂时故障。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做，也可以换一个模型或连接。',
  'provider_failed: overloaded':
    '模型服务繁忙（服务端过载），已自动重试仍未成功。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做。',
  'provider_failed: provider_output_empty':
    '模型服务结束了回答，却没有给出任何内容，这一步没有完成。任务已暂停；在输入框发“继续”再试，仍然如此请换一个模型。',
  'provider_failed: endpoint_fingerprint_changed':
    '这一步发出前，模型连接的设置被改过，所以没有用旧设置发送。任务已暂停；在输入框发“继续”会按新设置接着做。',
  'transport.content_encoding_unsupported':
    '模型服务的回复无法解码（压缩格式不支持），这一步没有完成。任务已暂停；检查代理或网关设置后在输入框发“继续”。',
  'transport.decompression_failed':
    '模型服务的回复无法解压，这一步没有完成。任务已暂停；检查代理或网关设置后在输入框发“继续”。',
  'transport.response_too_large':
    '模型服务的回复超过了大小上限，这一步没有完成。任务已暂停；在输入框发“继续”再试，仍然如此请检查代理或网关。',
  'transport.request_too_large':
    '这次发给模型的请求体积超过了单次发送上限（通常是上下文中图片或内容过大），请求没有发出。任务已暂停；请压缩上下文、减少图片或在服务商设置中调高每分钟上传上限后再试。',
  'network.upload_rate_limited':
    '短时间内向该服务商上传的数据量超过了本机配置的每分钟上传上限（常见于上下文中包含较多图片或大文件），自动等待重试后仍未通过。任务已暂停，过程输出仍可阅读；稍等片刻、压缩上下文或在模型服务商设置中调高每分钟上传上限后，在输入框发“继续”即可接着做。',
  'network.local_rate_limited':
    '短时间内向该服务商发出的请求过于密集，触发了 Aura 的本地保护限流，自动等待重试后仍未通过。任务已暂停，过程输出仍可阅读；稍等片刻在输入框发“继续”即可接着做。',
  // A Provider's own refusal whose code has no sentence of its own, by its kind; only when the
  // Provider replied, as Aura's own refusals before a request carry no status.
  '(QuotaOrBalance, HTTP Some(':
    '模型服务说额度或余额不足（或套餐用量已到上限），重试不会成功，所以没有自动重试。任务已暂停；充值或等额度恢复后在输入框发“继续”即可接着做，也可以换一个模型。',
  '(Authentication, HTTP Some(':
    '模型服务没有接受这个连接的密钥（认证失败）。任务已暂停；请到模型设置里检查或重新保存这个连接的密钥，然后在输入框发“继续”即可接着做。',
  '(Authorization, HTTP Some(':
    '模型服务拒绝了这一步：这个连接的密钥没有使用这个模型的权限。任务已暂停；请到服务商那边检查密钥的权限或套餐，或换一个模型，然后在输入框发“继续”即可接着做。',
  // A reply that does not follow the service's protocol; the decoder that read it records no status.
  '(Protocol, HTTP ':
    '模型服务返回的数据格式不符合预期，这一步没有完成。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做，也可以换一个模型。',
  // Every other kind of model failure, by the kind Core recorded.
  '(RateLimit, ':
    '模型服务限流（请求太频繁），已重试仍未成功。任务已暂停，过程输出仍可阅读；稍等一会儿在输入框发“继续”即可接着做，也可以换一个模型。',
  '(Transport, HTTP Some(':
    '模型服务的服务端出错，已重试仍未成功，可能是服务商或它的网关暂时故障。任务已暂停，过程输出仍可阅读；稍后在输入框发“继续”即可接着做，也可以换一个模型或连接。',
  '(Transport, HTTP None':
    '连接模型服务失败，已重试仍没有成功，可能是网络或代理暂时不通。任务已暂停，过程输出仍可阅读；网络恢复后在输入框发“继续”即可接着做。',
  '(StreamInterrupted, ':
    '与模型服务的连接中途断开，这一步没有完成，已自动重试仍未成功。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做。',
  '(InvalidRequest, ':
    '模型服务拒绝了这次请求（参数或内容不被接受），重试不会成功，所以没有自动重试。任务已暂停；可以换一个模型或思考档位，或检查这个连接的兼容设置后在输入框发“继续”。',
  '(ContentFilter, ':
    '模型服务的内容审核拦下了这一步，重试同样的内容不会通过。任务已暂停；可以改写或去掉触发审核的内容，或换一个模型，然后在输入框发“继续”。',
  '(UnsupportedModel, ':
    '服务商说没有这个模型（名称不对或已下线）。任务已暂停；请到模型设置里核对模型名称，或换一个模型后在输入框发“继续”。',
  '(UnsupportedParameter, ':
    '这个模型不接受请求里的某个参数，这一步没有完成。任务已暂停；请换一个思考档位或模型，或在连接设置里调整兼容选项后在输入框发“继续”。',
  '(ContextWindowExceeded, ':
    '模型服务商拒绝了这次请求，因为输入超出了它的上下文窗口。任务已暂停；请检查模型窗口设置，或换用窗口更大的模型后，在输入框发“继续”。',
  '(EmptyOutput, ':
    '模型服务结束了回答，却没有给出任何内容，这一步没有完成。任务已暂停；在输入框发“继续”再试，仍然如此请换一个模型。',
  '(Refusal, ':
    '模型拒绝回答这一步。任务已暂停，过程输出仍可阅读；可以换个说法在输入框说明下一步，或换一个模型。',
  '(InvalidToolCall, ':
    '模型给出的工具调用格式不对，这一步没有完成。任务已暂停，过程输出仍可阅读；在输入框发“继续”再试，仍然如此请换一个模型。',
  '(Persistence, ':
    'Aura 没能记下模型的回答，这一步没有完成。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做，仍然如此请重启 Aura。',
  '(Unknown, ':
    '模型服务出错，这一步没有完成（原因已记入 Core 日志）。任务已暂停，过程输出仍可阅读；在输入框发“继续”即可接着做，也可以换一个模型。',
  'tools.configuration_revision_conflict': '工具配置已在其他位置更新，请重新载入后再保存。',
  'tools.fixed_selection_invalid': '所选工具已发生变化，请重新载入工具列表。',
  'tools.dynamic_limit_must_be_positive': '动态工具上限必须为大于零的整数。',
  'tools.command_identity_conflict': '这次保存与原请求不一致，请重新打开设置核对。',
  'agent.model_binding_required': '请先选择模型，再点击“继续队列”。消息已保留。',
  'configuration.model_profile_not_selected': '请选择一个模型。',
  'model.profile_unavailable': '这个模型当前不可用，请检查模型设置或选择其他模型。',
  'agent.queue_paused': '队列已暂停，确认后可继续。',
  'agent.file_restore_in_progress': '会话正在进行文件回退。请等回退结束后核对再试。',
  'agent.submission_busy': '正在核对上次发送或准备退出。请稍后再试。',
  'agent.submission_pending': '请先核对上条消息是否发送成功，再发送这条草稿。',
  'agent.submission_protection_unavailable':
    '无法安全保存待确认消息。消息未发送，请保留草稿并检查系统加密服务。',
  'agent.submission_too_large': '暂时保存不了这么大的消息。消息未发送，请拆分正文或减少附件。',
  'agent.submission_reselect': '文件或引用可能已变化，请返回编辑并重新选择。',
  'agent.submission_stale': '发送状态已更新，请刷新会话再核对。',
  'agent.submission_unreadable': '无法解密上次的发送记录。请使用原账号登录系统后刷新会话。',
  'agent.submission_corrupt': '上次的发送记录不完整，未重发。请核对会话和队列。',
  'agent.submission_unknown': '还无法核对发送结果。请在连接恢复后刷新会话。',
  'checkpoint.busy': '另一次回退仍在进行。请稍后重新核对文件。',
  'checkpoint.stale': '预览后有文件发生变化，请重新核对再选择。',
  'checkpoint.conflict': '所选文件有冲突，已保留现状。请重新核对。',
  'checkpoint.read_only': '当前会话只读。可以保留现状继续，或先检查写入权限。',
  'agent.session_missing': '这个会话已不可用，请重新打开会话。',
  'session.title_conflict': '会话名称已发生变化，请关闭后重新命名。',
  'agent.core_restarted': '服务已重新启动，消息已保留，确认后可继续队列。',
  'agent.user_stopped': '任务已停止，消息已保留，确认后可继续队列。',
  'agent.stop_pending':
    '任务还没有完全停下：有一步还在收尾（例如等待命令退出）。停止请求已经记下，这一步结束后任务就会停下；也可以稍后再点一次“停止”。',
  'agent.protocol_not_completed': '本轮没有按协议提交完成。已停止自动继续，过程输出仍可阅读。',
  'agent.deterministic_correction_exhausted':
    '同一类参数错误在纠正后仍未修复，已停止本轮自动执行。',
  'agent.exact_artifact_unverified':
    '未核对到交付文件中要求逐字保留的内容，任务尚未完成。可以检查成品，或在输入框要求继续核对。',
  'agent.mode_switch_requires_idle':
    '切换 Plan 或 Goal 只能在空闲时开始。这条消息不会进入队列或追加。',
  'agent.queue_must_be_resolved_before_mode_start':
    '队列里还有消息。请先处理队列，再开启 Plan 或 Goal。',
  'agent.mode_switch_not_allowed': '当前模式仍在持续。请先在近期活动中终止，再开启另一种模式。',
  'task_lineage.revision_stale': '模式状态已变化，请重新载入后再操作。',
  'agent.mode_disposition_required': '请先决定是继续当前模式，还是跳过它。',
  'models.binding.credential_required':
    '这个模型所在的连接还没有可用凭据，请到模型设置里重新保存密钥后再选择。',
  'models.binding.output_limit_required': '这个模型需要先设置最大输出 Token 上限，才能被选中。',
  'models.binding.profile_disabled': '这个模型已被停用，请在模型设置中启用或选择其他模型。',
  'models.binding.profile_missing': '这个模型已不存在，请在模型设置中重新选择。',
  'models.binding.endpoint_missing': '这个模型所属的连接已不存在，请在模型设置中重新配置。',
  'agent.skills_need_new_turn':
    '选择的 Skill 只在开始新的一轮时使用：先移除 Skill 再追加，或等当前任务结束后发送。',
  'agent.skills_unavailable':
    '选择的 Skill 现在不能用（可能已停用、撤销信任或内容变了）。请移除它，或到 设置 → Skill 查看。',
  'agent.skills_too_many': '一次最多选择 20 个 Skill。',
  'hooks.turn_blocked':
    '一个 Hook 阻止了本轮开始，下面写明了是哪个 Hook 与原因。可在设置 → Hook 中查看或停用它。',
  'hooks.step_blocked':
    '一个 Hook 阻止了这一步调用模型，任务已中断。下面写明了是哪个 Hook 与原因。',
  'hooks.completion_blocked':
    'Hook 连续 3 次没有接受回答，已停止自动继续。过程输出仍可阅读，请在输入框说明下一步，或在设置 → Hook 中调整它。',
};
/** The newer Core areas refuse as `<code>: <sentence>`; the sentence is written for the user. */
const CODE_PREFIX = /^[a-z_]+(?:\.[a-z0-9_]+)+:\s*/u;
/** An internal code left inside a sentence (`agent.store_unknown`), unlike `fs.write` or `a.md`. */
const INTERNAL_CODE = /[a-z]+(?:\.[a-z0-9_]+)*\.[a-z0-9]+_[a-z0-9_]+/u;

/** A field of an error envelope, an Error or any other object that carries one. */
const field = (value: unknown, name: 'code' | 'message'): string | undefined => {
  if (typeof value !== 'object' || value === null) return undefined;
  const found = (value as Record<string, unknown>)[name];
  return typeof found === 'string' ? found : undefined;
};

/**
 * A request Core did not answer in time, or whose connection dropped: a command that may have
 * reached Core says its effect is not known and was not sent again; anything else, such as a read,
 * says no answer came, unless the caller's own sentence says what was not done. Main's English
 * messages are matched for callers that pass the message alone.
 */
const UNANSWERED: readonly (readonly [readonly string[], string, string])[] = [
  [
    ['ipc.request_timeout', 'Core request timed out'],
    'Aura Core 在规定时间内没有回复（可能正忙），这次操作是否已生效还不确定，所以没有自动重发；请稍后查看状态，确认没有生效再重试。',
    'Aura Core 在规定时间内没有回复（可能正忙），这次没有拿到结果；请稍后重试。',
  ],
  [
    ['ipc.transport_lost', 'Aura Core pipe disconnected', 'Transport is closed'],
    '与 Aura Core 的连接断开了（Core 可能崩溃或正在重启），这次操作是否已生效还不确定，没有自动重发；等 Core 恢复就绪后查看结果，再决定是否重试。',
    '与 Aura Core 的连接断开了（Core 可能崩溃或正在重启），这次没有拿到结果；等 Core 恢复就绪后重试。',
  ],
];

/** Main's statement that a command may already have reached Core: its outcome is not known. */
const mayHaveRun = (value: unknown): boolean => {
  if (typeof value !== 'object' || value === null) return false;
  const details = (value as { details?: unknown }).details;
  const recovery =
    typeof details === 'object' && details !== null
      ? (details as Record<string, unknown>).outcome_recovery
      : undefined;
  return (
    recovery === 'query_runtime.command_outcome_without_replay' ||
    recovery === 'terminal_input_unconfirmed_do_not_replay'
  );
};

const unanswered = (
  value: unknown,
  code: string | undefined,
  text: string,
  fallback: string | undefined,
): string | undefined => {
  const found = UNANSWERED.find(([keys]) =>
    keys.some((key) => key === code || (code === undefined && text.startsWith(key))),
  );
  if (found === undefined) return undefined;
  return mayHaveRun(value) ? found[1] : (fallback ?? found[2]);
};

/**
 * What the user reads for a failure from Core or Main: a known code gets its product sentence;
 * Core's own Chinese sentence is shown without its code; English exception text, transport details
 * and internal identifiers never reach the page — the caller's fallback says what to do instead.
 * Accepts an error envelope (`{ code, message }`), an Error or a string.
 */
export function userMessage(value: unknown, given?: string): string {
  const fallback = given ?? '操作未完成，请刷新状态后重试。';
  const code = field(value, 'code');
  const text = typeof value === 'string' ? value : (field(value, 'message') ?? '');
  const notAnswered = unanswered(value, code, text, given);
  if (notAnswered !== undefined) return notAnswered;
  if (code !== undefined && messages[code] !== undefined) return messages[code]!;
  // Core quotes filenames with 「」. They are user content, even when a name resembles a code.
  const diagnostics = text.replace(/「[^」]*」/gu, '');
  if (
    diagnostics.includes('provider_tool_call_binding_invalid') ||
    diagnostics.includes('wire name ')
  ) {
    const matched = /wire name (\S+)/u.exec(diagnostics);
    const name = matched?.[1]?.slice(0, 64);
    return name
      ? `模型返回的工具名称「${name}」不在这次请求的工具清单里。任务已中断，不会自动重放已完成的写入。`
      : '模型返回的工具名称不在这次请求的工具清单里。任务已中断，不会自动重放已完成的写入。';
  }
  // The user's own Hook refused the message: its name and reason are the whole answer.
  const refused = /hooks\.message_blocked:\s*([\s\S]+)$/u.exec(text)?.[1]?.trim();
  if (refused) return refused.slice(0, 500);
  const known = Object.entries(messages).find(([code]) => diagnostics.includes(code));
  if (known) return known[1];
  // Never expose internal identifiers, transport details or English exception text.
  const sentence = text.replace(CODE_PREFIX, '').trim();
  return /[\u3400-\u9fff]/u.test(sentence) &&
    !INTERNAL_CODE.test(diagnostics.replace(CODE_PREFIX, ''))
    ? sentence.slice(0, 600)
    : fallback;
}

/**
 * Why the queue stopped starting its messages: the cause in a sentence, that the messages are
 * kept, and what to do. A cause whose own sentence already says what to do is shown as it is.
 */
export function queuePauseMessage(reason: unknown): string | undefined {
  if (reason === 'agent.inbox.user_paused') return undefined;
  if (reason === 'agent.inbox.restart_paused') return '重启后队列已暂停。';
  const cause = userMessage(reason, '');
  if (cause.includes('继续队列')) return cause;
  return cause
    ? `排队的消息没能自动开始：${cause.replace(/[。.]+$/u, '')}。消息已保留；处理后点“继续队列”。`
    : '排队的消息没能自动开始，原因没有记下。消息已保留；点“继续队列”再试，仍不行时重启 Aura。';
}

/** A restart settles an unfinished turn; nothing it had not finished is replayed. */
const RESTART_NEXT_STEP = '仍然不行时可以重启 Aura，启动时会收尾这一轮，不会重放没有完成的操作。';

/**
 * What a 停止 that did not finish says, instead of only "停止未确认": why,
 * what it means for the turn, and what to do next.
 */
export function stopFailureMessage(error: unknown): string {
  const code = field(error, 'code');
  if (code === 'request_timeout' || code === 'ipc.request_timeout')
    return `服务没有及时回复，这一轮可能仍在停止中。请稍后查看任务状态，仍在运行就再点一次“停止”；${RESTART_NEXT_STEP}`;
  return userMessage(
    error,
    `停止没有确认：服务没能确认这一轮已经停下。请稍后再点一次“停止”；${RESTART_NEXT_STEP}`,
  );
}

/** What a background read that will be tried again says when Core did not answer it. */
export const READ_RETRYING =
  '暂时读不到最新内容（Aura Core 没有及时回复），下面是上次读到的内容；会自动重试。';

/** Whether `error` says Core did not answer, the connection to it dropped, or it is not ready. */
export const coreUnreachable = (error: unknown): boolean =>
  ['ipc.request_timeout', 'ipc.transport_lost', 'ipc.core_not_ready', 'request_timeout'].includes(
    field(error, 'code') ?? '',
  );

/** Whether a stop is still under way (its last step is ending) rather than refused. */
export const stopStillEnding = (error: unknown): boolean =>
  field(error, 'code') === 'agent.stop_pending' ||
  (field(error, 'message') ?? '').startsWith('agent.stop_pending');
