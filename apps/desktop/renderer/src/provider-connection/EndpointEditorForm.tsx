import type { EndpointAuthScheme, ModelApiFormat } from '@aura/contracts/generated';
import * as Collapsible from '@radix-ui/react-collapsible';
import { useState } from 'react';
import { ENDPOINT_API_TYPES } from '../model-settings-types';
import type { EndpointEditorField } from '../provider-connection-validation';
import { ExpandIcon } from '../tool-icon';
import { FormRow, FormRows } from '../ui/FormRow';
import { AdvancedFields } from './AdvancedFields';
import { CompatibilityRecord } from './CompatibilityRecord';
import { CredentialFields } from './CredentialFields';
import type { DiscoveryModeChoice } from './endpoint-draft';
import { EndpointOperationHistory } from './EndpointOperationHistory';
import { ALL_ROUTES_VARIANT } from './model-routes';
import type { ProviderConnection } from './useProviderConnection';

/** Fields with defaults or that most connections leave empty; they open by themselves when
 *  one of them needs attention. */
const ADVANCED_FIELDS: readonly EndpointEditorField[] = [
  'connect_ms',
  'first_event_ms',
  'stream_idle_ms',
  'total_ms',
  'max_parallel_model_requests',
];

const SUGGESTED = '来自 models.dev 的未保存建议';

/** One connection's fields: preset, address, API type, key, model list and limits. */
export function EndpointEditorForm({ connection }: { connection: ProviderConnection }) {
  const {
    onNotify,
    apiFormat,
    discoveryMode,
    chatInstructionRole,
    chatOutputTokenField,
    selectedPresetVariantId,
    setSelectedPresetVariantId,
    urlParameters,
    existingEndpoint,
    presetVariants,
    provider,
    routeVariants,
    unconnectedVariants,
    allRoutesSelected,
    clearServerFieldError,
    fieldIssue,
    renderFieldIssue,
    controlValidationProps,
  } = connection;
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const advancedIssue = ADVANCED_FIELDS.some((field) => fieldIssue(field) !== undefined);
  /** A field changed by hand is the user's own: no longer the preset's. */
  const own = (field: EndpointEditorField) => {
    clearServerFieldError(field);
    setSelectedPresetVariantId('');
  };
  // The values of the user's own the chosen address takes, one field each.
  const parameterInputs = urlParameters.map((parameter) => {
    const field = `parameter:${parameter.name}` as const;
    return (
      <FormRow key={parameter.name} issue={renderFieldIssue(field)} name={parameter.display_name}>
        <input
          {...controlValidationProps(field)}
          aria-label={parameter.display_name}
          placeholder={`例如 ${parameter.example}`}
          type="text"
          value={connection.parameterValues[parameter.name] ?? ''}
          onChange={(event) => connection.setUrlParameterValue(parameter, event.target.value)}
        />
      </FormRow>
    );
  });

  const choosePreset = (id: string) => {
    if (id === ALL_ROUTES_VARIANT) return connection.selectAllRoutes();
    const preset = presetVariants.find((variant) => variant.variant_id === id);
    if (preset === undefined) return setSelectedPresetVariantId('');
    connection.applyPresetVariant(preset);
    connection.setConnectionName(preset.display_name);
  };

  return (
    <form
      className="connection-form"
      id={connection.formId}
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void connection.saveEndpoint();
      }}
    >
      {allRoutesSelected ? null : renderFieldIssue('display_name')}
      {existingEndpoint === undefined ? null : (
        <EndpointOperationHistory endpointId={existingEndpoint.id} onNotify={onNotify} />
      )}
      <FormRows>
        {presetVariants.length === 0 ? null : (
          <FormRow name="预设" wide>
            <select
              aria-label="Aura 连接预设"
              className="small-field"
              value={selectedPresetVariantId}
              onChange={(event) => choosePreset(event.target.value)}
            >
              <option value="">自定义</option>
              {existingEndpoint === undefined && unconnectedVariants.length > 0 ? (
                <option value={ALL_ROUTES_VARIANT}>
                  {provider.name}{' '}
                  {unconnectedVariants.length === routeVariants.length ? '全部连接' : '其余连接'}
                </option>
              ) : null}
              {presetVariants.map((variant) => (
                <option key={variant.variant_id} value={variant.variant_id}>
                  {variant.display_name}
                  {variant.recommended ? '（推荐）' : ''}
                </option>
              ))}
            </select>
          </FormRow>
        )}
        {allRoutesSelected ? (
          <>
            <FormRow name="连接" wide>
              <input
                aria-label="将保存的连接"
                className="small-field"
                readOnly
                type="text"
                value={unconnectedVariants.map((variant) => variant.display_name).join('、')}
              />
            </FormRow>
            {parameterInputs}
          </>
        ) : (
          <>
            {parameterInputs}
            <FormRow issue={renderFieldIssue('base_url')} name="地址" wide>
              <input
                {...controlValidationProps('base_url')}
                aria-label="Base URL"
                placeholder="例如 https://api.example.com/v1"
                readOnly={urlParameters.length > 0}
                title={connection.baseUrlSuggestionActive ? SUGGESTED : undefined}
                type="url"
                value={urlParameters.length > 0 ? connection.effectiveBaseUrl : connection.baseUrl}
                onChange={(event) => {
                  own('base_url');
                  connection.setBaseUrlSuggestionActive(false);
                  connection.setBaseUrl(event.target.value);
                }}
              />
              {connection.baseUrlSuggestionActive ? <Suggested /> : null}
            </FormRow>
            <FormRow issue={renderFieldIssue('api_format')} name="API 类型">
              <select
                {...controlValidationProps('api_format')}
                aria-label="API 类型"
                title={connection.protocolSuggestionActive ? SUGGESTED : undefined}
                value={apiFormat}
                onChange={(event) => {
                  own('api_format');
                  connection.setProtocolSuggestionActive(false);
                  connection.setApiFormat(event.target.value as ModelApiFormat | '');
                }}
              >
                <option value="">请选择</option>
                {ENDPOINT_API_TYPES.map((type) => (
                  <option key={type.value} value={type.value}>
                    {type.label}
                  </option>
                ))}
              </select>
              {connection.protocolSuggestionActive ? <Suggested /> : null}
            </FormRow>
            <FormRow issue={renderFieldIssue('auth_scheme')} name="认证方式">
              <select
                {...controlValidationProps('auth_scheme')}
                aria-label="认证方式"
                value={connection.authScheme}
                onChange={(event) => {
                  own('auth_scheme');
                  connection.setProtocolSuggestionActive(false);
                  const next = event.target.value as EndpointAuthScheme;
                  connection.setAuthScheme(next);
                  if (next === 'none') connection.secretInputRef.current?.clear();
                }}
              >
                <option value="none">无需认证</option>
                <option value="open_ai_bearer_api_key">OpenAI Bearer API Key</option>
                <option value="anthropic_api_key">Anthropic API Key</option>
              </select>
            </FormRow>
            <FormRow hint="向这个连接获取模型列表的方式" name="模型列表">
              <select
                aria-label="模型列表"
                className="small-field"
                value={discoveryMode}
                onChange={(event) => {
                  setSelectedPresetVariantId('');
                  connection.setDiscoveryMode(event.target.value as DiscoveryModeChoice);
                }}
              >
                <option value="automatic">自动</option>
                <option value="custom">自定义路径</option>
                <option value="disabled">不获取</option>
              </select>
            </FormRow>
            {discoveryMode === 'custom' ? (
              <FormRow issue={renderFieldIssue('models_path')} name="列表路径">
                <input
                  {...controlValidationProps('models_path')}
                  aria-label="列表路径"
                  placeholder="例如 /v1/models"
                  type="text"
                  value={connection.modelsPath}
                  onChange={(event) => {
                    own('models_path');
                    connection.setModelsPath(event.target.value);
                  }}
                />
              </FormRow>
            ) : null}
            {apiFormat === 'open_ai_chat_completions' ? (
              <>
                <FormRow
                  hint="系统指令用哪种消息角色发送"
                  issue={renderFieldIssue('chat_instruction_role')}
                  name="指令角色"
                >
                  <select
                    {...controlValidationProps('chat_instruction_role')}
                    aria-label="指令角色"
                    aria-required="true"
                    value={chatInstructionRole}
                    onChange={(event) => {
                      own('chat_instruction_role');
                      connection.setChatInstructionRole(
                        event.target.value as typeof chatInstructionRole,
                      );
                    }}
                  >
                    <option value="">请选择</option>
                    <option value="developer">developer</option>
                    <option value="system">system</option>
                  </select>
                </FormRow>
                <FormRow
                  hint="最大输出用哪个字段发送"
                  issue={renderFieldIssue('chat_output_token_field')}
                  name="输出字段"
                >
                  <select
                    {...controlValidationProps('chat_output_token_field')}
                    aria-label="输出字段"
                    aria-required="true"
                    value={chatOutputTokenField}
                    onChange={(event) => {
                      own('chat_output_token_field');
                      connection.setChatOutputTokenField(
                        event.target.value as typeof chatOutputTokenField,
                      );
                    }}
                  >
                    <option value="">请选择</option>
                    <option value="max_completion_tokens">max_completion_tokens</option>
                    <option value="max_tokens">max_tokens</option>
                  </select>
                </FormRow>
              </>
            ) : null}
          </>
        )}
      </FormRows>
      <CredentialFields connection={connection} />
      <Collapsible.Root open={advancedOpen || advancedIssue} onOpenChange={setAdvancedOpen}>
        <Collapsible.Trigger className="fold-row" type="button">
          <ExpandIcon open={advancedOpen || advancedIssue} />
          高级设置
        </Collapsible.Trigger>
        <Collapsible.Content>
          <AdvancedFields connection={connection} />
        </Collapsible.Content>
      </Collapsible.Root>
      {existingEndpoint === undefined ? null : <CompatibilityRecord connection={connection} />}
    </form>
  );
}

const Suggested = () => (
  <b className="tag" title={SUGGESTED}>
    建议
  </b>
);
