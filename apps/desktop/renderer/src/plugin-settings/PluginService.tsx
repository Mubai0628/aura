import type { PluginView } from '@aura/contracts/generated';
import { SwitchRow } from '../ui/SettingRow';
import { serviceStatusLabel } from './plugin-labels';

/** A plugin's background service: its switch and what it is doing now. */
export function PluginService({
  plugin,
  busy,
  onSwitch,
}: {
  plugin: PluginView;
  busy: boolean;
  onSwitch: (on: boolean) => void;
}) {
  const service = plugin.service;
  if (!service) return null;
  const shown = serviceStatusLabel(service.status);
  return (
    <section aria-label="后台服务">
      <SwitchRow
        checked={service.on}
        disabled={busy}
        label={`${plugin.name} 的后台服务`}
        name="后台服务"
        onChange={onSwitch}
      >
        <span className="setting-value" data-tone={shown.tone}>
          {shown.label}
        </span>
      </SwitchRow>
      {shown.detail ? (
        <p className="plugin-service-detail" role={shown.tone === 'danger' ? 'alert' : undefined}>
          {shown.detail}
        </p>
      ) : null}
    </section>
  );
}
