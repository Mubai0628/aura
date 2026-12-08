import type { PackageSummaryV1 } from '@aura/contracts/generated';
import { CredentialList } from '../tool-credentials/CredentialList';
import { GroupName } from '../ui/SettingsPage';
import type { PackageAct, PackageCall } from './usePackages';
import { fingerprintPrefix } from './package-text';

/** An installed package: its tools, and the key each HTTP tool may send to its one address. */
export function PackageInstalled({
  summary,
  call,
  act,
  busy,
}: {
  summary: PackageSummaryV1;
  call: PackageCall;
  act: PackageAct;
  busy: boolean;
}) {
  const { installed } = summary;
  if (installed == null) return null;
  return (
    <section aria-label="已安装的工具包">
      <p className="page-note">
        {installed.version.package_version} · 指纹{' '}
        <code>{fingerprintPrefix(installed.version.package_fingerprint.hex)}</code> ·{' '}
        {installed.trusted ? (installed.enabled ? '已启用' : '已停用') : '已撤销信任'}
      </p>
      {installed.tools.map((tool) => {
        const slot = tool.credential;
        return (
          <section key={tool.tool_key} aria-label={tool.display_name}>
            <GroupName name={tool.display_name}>
              <code>{tool.canonical_name}</code>
            </GroupName>
            {slot == null || !installed.trusted ? null : (
              <>
                <p className="page-note">
                  凭据只会发送到 <code>{slot.origin}</code>
                </p>
                <CredentialList
                  bound={slot.binding}
                  disabled={busy}
                  site={slot.origin}
                  target={slot.target}
                  onStop={() =>
                    void act(async () =>
                      slot.binding == null
                        ? undefined
                        : call('packages.credential.clear', {
                            package_id: summary.package_id,
                            tool_key: tool.tool_key,
                            slot_key: slot.slot_key,
                            expected_binding_revision: slot.binding.revision,
                          }),
                    )
                  }
                  onUse={(record) =>
                    void act(async () =>
                      call('packages.credential.bind', {
                        package_id: summary.package_id,
                        tool_key: tool.tool_key,
                        slot_key: slot.slot_key,
                        credential_id: record.credential_id,
                        credential_revision: record.credential_revision,
                        expected_binding_revision: slot.binding?.revision ?? null,
                      }),
                    )
                  }
                />
              </>
            )}
          </section>
        );
      })}
    </section>
  );
}
