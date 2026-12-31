import { expect, test } from 'vitest';
import { stopFailureMessage, userMessage } from './user-message';

// A refused model binding must tell the user what to do; the Core names the real
// reason (`models.binding.*`), and the Renderer must not fall back to the generic
// "operation not completed" copy or leak the English envelope text.
test('binding refusals explain the next action in product copy', () => {
  expect(userMessage('models.binding.credential_required')).toContain('凭据');
  expect(userMessage('models.binding.output_limit_required')).toContain('最大输出');
  expect(userMessage('models.binding.profile_disabled')).toContain('停用');
  expect(userMessage('models.binding.profile_missing')).toContain('重新选择');
  expect(userMessage('models.binding.endpoint_missing')).toContain('连接');
});

test.each([
  ['agent.submission_busy', '正在核对'],
  ['agent.submission_pending', '上条消息'],
  ['agent.submission_protection_unavailable', '草稿'],
  ['agent.submission_too_large', '附件'],
  ['agent.submission_reselect', '重新选择'],
  ['agent.submission_stale', '刷新'],
  ['agent.submission_unreadable', '原账号'],
  ['agent.submission_corrupt', '未重发'],
  ['agent.submission_unknown', '核对'],
  ['checkpoint.read_only', '只读'],
])('pending send and restore failures give a safe recovery path for %s', (code, expected) => {
  const copy = userMessage({ code, message: 'private exception' });
  expect(copy).toContain(expected);
  expect(copy).not.toContain(code);
  expect(copy).not.toContain('private');
});

test('unknown technical text still falls back instead of reaching the user', () => {
  expect(userMessage('models.configuration.failed')).toBe('操作未完成，请刷新状态后重试。');
});

test('an attachment refusal retains a quoted real filename and Core’s Chinese reason', () => {
  const sentence = '「SaveTik.io_7638307602505000000.mp4」不在这个对话的工作区里，请先放进工作区。';
  expect(userMessage(`agent.attachment_outside_workspace: ${sentence}`, '消息未发送。')).toBe(
    sentence,
  );
  expect(userMessage('读取失败（agent.store_unknown），请重试。', '消息未发送。')).toBe(
    '消息未发送。',
  );
  for (const filename of ['agent.session_missing.mp4', 'model_transport_connect_timeout.mp4']) {
    const reason = `「${filename}」无法读取，请选择其他文件。`;
    expect(userMessage(`agent.attachment_unreadable: ${reason}`)).toBe(reason);
  }
});

test.each(['tool_policy', 'security_authority', 'model_authority'])(
  'a configuration refusal directs recovery without displaying the envelope (%s)',
  (capability) => {
    const text = userMessage(
      `This capability is unavailable: core.${capability}.config_unavailable`,
    );
    expect(text).toContain('恢复');
    expect(text).toContain('设置');
    expect(text).not.toContain('core.');
    expect(text).not.toContain('This capability');
  },
);

// The newer Core areas refuse as `<code>: <sentence>`. The sentence is written for the user;
// the code is not. Before, any dotted identifier sent the whole text to the generic fallback.
test('a refusal written as code and sentence shows the sentence only', () => {
  expect(userMessage('git.remote_required: 请指定已配置的远端，或先为本地分支设置上游。')).toBe(
    '请指定已配置的远端，或先为本地分支设置上游。',
  );
  expect(userMessage(new Error('plugins.invalid: 插件清单缺少 name 字段。'))).toBe(
    '插件清单缺少 name 字段。',
  );
  expect(userMessage('fs.write 需要你的确认。')).toBe('fs.write 需要你的确认。');
  expect(userMessage('terminal.ended: Core stopped; open a new terminal', '终端已结束。')).toBe(
    '终端已结束。',
  );
  expect(userMessage('请稍后再试（agent.store_unknown）', '未完成。')).toBe('未完成。');
});

test('an error envelope is read by its code first, then by its own sentence', () => {
  expect(
    userMessage({
      code: 'models.binding.credential_required',
      message: 'This Endpoint has no usable credential, so the model cannot be bound.',
    }),
  ).toContain('凭据');
  expect(
    userMessage({ code: 'git.status_failed', message: 'git.status_failed: 读取状态失败。' }),
  ).toBe('读取状态失败。');
  expect(userMessage({ code: 'models.unknown', message: 'Something broke.' }, '没有保存。')).toBe(
    '没有保存。',
  );
});

test('a Hook refusal of a message shows the Hook and its reason, not the code', () => {
  expect(
    userMessage('hooks.message_blocked: Hook policy 没有接收这条消息：请先写测试 (see rule 2.1)'),
  ).toBe('Hook policy 没有接收这条消息：请先写测试 (see rule 2.1)');
  expect(userMessage('hooks.turn_blocked')).toContain('设置 → Hook');
  expect(userMessage('hooks.step_blocked')).toContain('Hook');
  expect(userMessage('hooks.completion_blocked')).toContain('连续 3 次');
});

// A step that ended on an error Core did not expect, or a compaction that did not succeed, says
// that the task paused and how to go on, instead of only "任务暂时中断".
test('an unexpected step failure and a failed compaction say the task paused and how to go on', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  const unexpected = userMessage('agent.execution_interrupted', fallback);
  expect(unexpected).not.toBe(fallback);
  expect(unexpected).toContain('继续');
  const compaction = userMessage('context.compaction_failed: Failed { .. }', fallback);
  expect(compaction).toContain('压缩');
  expect(compaction).toContain('继续');
  const looped = userMessage(
    'agent.provider_failed: model_reasoning_loop (StreamInterrupted, HTTP None)',
    fallback,
  );
  expect(looped).toContain('同一段');
  expect(looped).toContain('继续');
  const leaked = userMessage(
    'agent.provider_failed: model_leaked_tool_markup (StreamInterrupted, HTTP None)',
    fallback,
  );
  expect(leaked).toContain('内部标记');
  expect(leaked).toContain('继续');
});

// Two tasks stopped with only "任务暂时中断"; Core had stored why.
test('a model service that could not be reached says so and what to do next', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  const stored = 'agent.provider_failed: model_transport_connect_timeout (Transport, HTTP None)';
  const said = userMessage(stored, fallback);
  expect(said).not.toBe(fallback);
  expect(said).toContain('连接模型服务超时');
  expect(said).toContain('继续');
  const late = 'agent.provider_failed: model_transport_firstevent_timeout (Transport, HTTP None)';
  expect(userMessage(late, fallback)).toContain('First Event Timeout');
  const failed = 'agent.provider_failed: model_transport_failed (Transport, HTTP None)';
  expect(userMessage(failed, fallback)).toContain('连接模型服务失败');
  const uploadLimited = 'agent.provider_failed: network.upload_rate_limited (RateLimit, HTTP None)';
  expect(userMessage(uploadLimited, fallback)).toContain('每分钟上传上限');
  expect(userMessage(uploadLimited, fallback)).not.toContain('网络或代理');
  const localLimited = 'agent.provider_failed: network.local_rate_limited (RateLimit, HTTP None)';
  expect(userMessage(localLimited, fallback)).toContain('本地保护限流');
  const tooLarge = 'agent.provider_failed: transport.request_too_large (Transport, HTTP None)';
  expect(userMessage(tooLarge, fallback)).toContain('单次发送上限');
});

// Every failure Core stored for them says what happened and what to do next.
test('a model service that answered badly or failed midway says so and what to do next', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  const said = (code: string, kind = 'Protocol') =>
    userMessage(`agent.provider_failed: ${code} (${kind}, HTTP None)`, fallback);
  for (const code of [
    'provider_sse_invalid',
    'agent.transport_interrupted',
    'request_timeout',
    'internal_server_error',
    'rate_limit_exceeded',
  ]) {
    expect(said(code), code).not.toBe(fallback);
    expect(said(code), code).toContain('继续');
  }
  expect(said('provider_sse_invalid')).toContain('数据');
  expect(said('agent.transport_interrupted')).toContain('没有自动重发');
  expect(said('internal_server_error', 'Transport')).toContain('服务端');
  expect(said('context_length_exceeded')).toContain('上下文');
});

// A Chat Completions stream that broke its protocol (a finish reason sent twice, the end of the
// reply never sent) stopped a task with only the generic sentence.
test('a reply that does not follow the service protocol says so and what to do next', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  for (const code of [
    'openai_chat_content_after_finish',
    'openai_chat_terminal_missing',
    'provider_content_type_invalid',
  ]) {
    const said = userMessage(`agent.provider_failed: ${code} (Protocol, HTTP None)`, fallback);
    expect(said, code).toContain('数据格式不符合预期');
    expect(said, code).toContain('继续');
    expect(said, code).toContain('换一个模型');
  }
  // A code with a sentence of its own keeps it.
  const sse = userMessage('agent.provider_failed: provider_sse_invalid (Protocol, HTTP None)');
  expect(sse).toContain('无法解析');
});

// An overloaded service says so, and that it was asked again.
test('an overloaded model service says so and that it was retried', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  for (const code of [
    'server_is_overloaded',
    'overloaded_error',
    'service_unavailable',
    'request_timeout',
  ]) {
    const said = userMessage(`agent.provider_failed: ${code} (Protocol, HTTP None)`, fallback);
    expect(said, code).not.toBe(fallback);
    expect(said, code).toContain('自动重试');
    expect(said, code).toContain('继续');
  }
});

// A Provider that refused the step for a setting of the user's own account there, or because
// its plan serves other clients only, says which and what to do; none of these is sent again.
test('a refusal by the provider account says which setting and what to do next', () => {
  const fallback = '任务暂时中断。过程输出仍可阅读，请在输入框说明下一步。';
  const said = (code: string, kind: string, status: string) =>
    userMessage(`agent.provider_failed: ${code} (${kind}, HTTP ${status})`, fallback);
  const region = said('provider_account_region', 'Authorization', 'Some(403)');
  expect(region).toContain('区域');
  const policy = said('provider_account_data_policy', 'Authorization', 'Some(404)');
  expect(policy).toContain('训练');
  const client = said('provider_client_not_allowed', 'Authorization', 'Some(403)');
  expect(client).toContain('不会冒充');
  expect(client).toContain('普通 API');
  for (const sentence of [region, policy, client]) {
    expect(sentence).toContain('没有自动重试');
    expect(sentence).toContain('继续');
  }
  expect(policy).not.toBe(region);
  // A Provider's own code with no sentence of its own is told by its kind.
  expect(said('insufficient_quota', 'QuotaOrBalance', 'Some(429)')).toContain('余额');
  expect(said('invalid_api_key', 'Authentication', 'Some(401)')).toContain('密钥');
  const denied = said('permission_denied', 'Authorization', 'Some(403)');
  expect(denied).toContain('权限');
  expect(denied).not.toBe(region);
  // Aura's own refusal before any reply is not the Provider's.
  expect(said('credential.binding_mismatch', 'Authentication', 'None')).toBe(fallback);
});

test('a read Core did not answer says no answer came; a command that may have run says its effect is unknown', () => {
  const sent = { outcome_recovery: 'query_runtime.command_outcome_without_replay' };
  expect(
    userMessage({ code: 'ipc.request_timeout', message: 'Core request timed out: x' }),
  ).toContain('这次没有拿到结果');
  expect(
    userMessage(
      { code: 'ipc.transport_lost', message: 'Aura Core pipe I/O failed' },
      '设置读取失败，请重试。',
    ),
  ).toBe('设置读取失败，请重试。');
  expect(
    userMessage(
      { code: 'ipc.transport_lost', message: 'Transport is closed', details: sent },
      '没有保存。',
    ),
  ).toContain('是否已生效还不确定');
  expect(
    userMessage({ code: 'ipc.request_timeout', message: 'x', details: sent }, '没有保存。'),
  ).toContain('是否已生效还不确定');
  expect(
    userMessage(
      { code: 'ipc.request_timeout', message: 'x', details: { outcome_recovery: 'not_sent' } },
      '消息未发送。',
    ),
  ).toBe('消息未发送。');
  expect(userMessage('Core request timed out: settings.get')).toContain('这次没有拿到结果');
});

test('a stop Core did not answer in time says the turn may still be stopping', () => {
  expect(
    stopFailureMessage({ code: 'ipc.request_timeout', message: 'Core request timed out' }),
  ).toMatch(/^服务没有及时回复，这一轮可能仍在停止中。/u);
});

test('HTTP 429 server_error RateLimit reports overload/rate-limit copy while 503 reports server error', () => {
  const rateLimitCopy = userMessage(
    'agent.provider_failed: server_error (RateLimit, HTTP Some(429))',
  );
  expect(rateLimitCopy).toContain('HTTP 429');
  expect(rateLimitCopy).toContain('过载或限流');
  expect(rateLimitCopy).toContain('继续');

  const serverCopy = userMessage('agent.provider_failed: server_error (Transport, HTTP Some(503))');
  expect(serverCopy).toContain('服务端出错');
  expect(serverCopy).not.toContain('HTTP 429');
});
