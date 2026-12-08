import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { COMPATIBILITY_TEXT } from './model-failure-words';
import type { ProviderConnection } from './useProviderConnection';

/** What a connection learned about its provider, with the way to forget it. */
export function CompatibilityRecord({ connection }: { connection: ProviderConnection }) {
  const record = connection.compatibility?.compatibility ?? undefined;
  const lines =
    record === undefined
      ? []
      : [
          ...record.output_token_field_aliases.map(
            (alias) =>
              `${alias.provider_model_name}：${alias.configured_field} → ${alias.effective_field}`,
          ),
          ...record.unsupported_features.map((feature) => `不支持 ${feature}`),
          ...record.unsupported_parameters.map((parameter) => `不支持参数 ${parameter}`),
        ];
  if (!lines.length && !connection.compatibilityUnread) return null;
  return (
    <section aria-label={COMPATIBILITY_TEXT.heading}>
      <header className="group-name">
        <h3>{COMPATIBILITY_TEXT.heading}</h3>
        {lines.length ? <b>{lines.length}</b> : null}
        <div className="tile-actions">
          <Stone
            disabled={connection.busy || connection.writesDisabled}
            label="重置兼容记录"
            tip={COMPATIBILITY_TEXT.reset}
            onClick={() => void connection.resetCompatibility()}
          >
            <ToolIcon name="undo-2" />
          </Stone>
        </div>
      </header>
      {connection.compatibilityUnread ? <p>{COMPATIBILITY_TEXT.unread}</p> : null}
      <ul className="compatibility-list">
        {lines.map((line) => (
          <li key={line}>
            <code>{line}</code>
          </li>
        ))}
      </ul>
    </section>
  );
}
