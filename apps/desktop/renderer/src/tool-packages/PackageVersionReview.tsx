import { useEffect, useMemo, useState } from 'react';

import { AppIcon } from '../app-icons';
import type {
  CanonicalToolPackageToolV1,
  PackageConformancePreparationV1,
  PackageConformanceViewV1,
  PackageToolSettingsV1,
  PackageVersionViewV1,
} from '@aura/contracts/generated';
import type { PackageAct, PackageCall } from './usePackages';
import {
  CAPABILITY_TEXT,
  REASON_TEXT,
  STATE_TEXT,
  directoryText,
  fingerprintPrefix,
  httpTarget,
} from './package-text';
import { GroupName } from '../ui/SettingsPage';
import { SettingsForm } from './PackageSettingsForm';
import { settingsNeeded } from './package-settings';

interface Props {
  view: PackageVersionViewV1;
  call: PackageCall;
  act: PackageAct;
  busy: boolean;
  onInstalled: () => void;
}

/** One imported version: what it asks for, its verification, and the install approval. */
export function PackageVersionReview({ view, call, act, busy, onInstalled }: Props) {
  const preview = view.preview;
  const manifest = preview.content.manifest;
  const [conformance, setConformance] = useState<PackageConformanceViewV1>(view.conformance);
  const [prepared, setPrepared] = useState<PackageConformancePreparationV1>();
  const [settings, setSettings] = useState<PackageToolSettingsV1[]>(view.settings);
  const [settingsValid, setSettingsValid] = useState(true);
  const reference = useMemo(
    () => ({
      package_id: preview.version.package_id,
      package_version: preview.version.package_version,
      package_fingerprint: preview.version.package_fingerprint,
    }),
    [preview.version],
  );
  const running = conformance.state === 'running';
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => {
      void call('packages.conformance.get', reference).then((next) => {
        if (next !== undefined) setConformance(next);
      });
    }, 1000);
    return () => clearInterval(timer);
  }, [running, call, reference]);
  const unsupported = preview.runtimes.some(
    (runtime) => runtime.support === 'program_credential_unsupported',
  );
  const programs = preview.runtimes.some((runtime) => runtime.execution_location === 'user_job');
  const prepare = () =>
    void act(async () => {
      const value = await call('packages.conformance.prepare', {
        version: conformance.version,
        settings,
      });
      setPrepared(value);
      return value;
    });
  const start = () =>
    void act(async () => {
      if (prepared === undefined) return undefined;
      setPrepared(undefined);
      const value = await call('packages.conformance.start', {
        preparation_id: prepared.preparation_id,
        preview_hash: prepared.preview_hash,
      });
      if (value !== undefined) setConformance(value);
      return value;
    });
  const cancel = () =>
    void act(async () => {
      if (conformance.run_id == null) return undefined;
      const value = await call('packages.conformance.cancel', {
        version: reference,
        run_id: conformance.run_id,
      });
      if (value !== undefined) setConformance(value);
      return value;
    });
  const install = () =>
    void act(async () => {
      if (conformance.report_hash == null) return undefined;
      const value = await call('packages.install', {
        version: conformance.version,
        expected_package_revision: view.package_revision,
        report_hash: conformance.report_hash,
      });
      if (value !== undefined) onInstalled();
      return value;
    });
  return (
    <section aria-label="工具包版本" className="package-review">
      <p className="page-note">
        <code>{manifest.package_key}</code> {manifest.package_version} · 指纹{' '}
        <code>{fingerprintPrefix(preview.version.package_fingerprint.hex)}</code>
        <i
          className="tag"
          data-tone={
            conformance.state === 'succeeded'
              ? undefined
              : conformance.state === 'failed'
                ? 'danger'
                : 'warning'
          }
        >
          {STATE_TEXT[conformance.state]}
        </i>
      </p>
      {programs ? (
        <p className="package-warning" role="note">
          <AppIcon name="warning" />
          这个包的代码会以你的 Windows
          用户身份运行，与终端相同，不是沙箱。只安装你信任的作者提供的包。
        </p>
      ) : null}
      {unsupported ? (
        <p role="alert">
          这个包有运行程序的工具声明了凭据。运行程序的工具不能使用 Aura 保存的凭据，因此不能安装。
        </p>
      ) : null}
      {manifest.tools.map((tool) => (
        <ToolFacts
          key={tool.tool_key}
          directory={preview.runtimes.find((runtime) => runtime.tool_key === tool.tool_key)}
          tool={tool}
        />
      ))}
      {settingsNeeded(manifest.tools) ? (
        <SettingsForm
          disabled={busy || running || prepared !== undefined}
          settings={settings}
          tools={manifest.tools}
          onChange={(next, valid) => {
            setSettings(next);
            setSettingsValid(valid);
          }}
        />
      ) : null}
      <ConformanceReport conformance={conformance} />
      {prepared === undefined ? (
        <div className="package-actions">
          {running ? (
            <button className="button" disabled={busy} type="button" onClick={cancel}>
              取消验证
            </button>
          ) : (
            <button
              className={conformance.state === 'succeeded' ? 'button' : 'button is-primary'}
              disabled={busy || unsupported || !settingsValid}
              type="button"
              onClick={prepare}
            >
              {conformance.state === 'not_run' ? '准备验证' : '重新验证'}
            </button>
          )}
          {conformance.state === 'succeeded' && conformance.report_hash != null ? (
            <button
              className="button is-primary"
              disabled={busy || unsupported}
              type="button"
              onClick={install}
            >
              安装：信任这个版本并启用
            </button>
          ) : null}
        </div>
      ) : (
        <div aria-label="批准运行验证" className="package-approval" role="group">
          <p>
            验证会按包里声明的用例运行一次它的工具。运行程序的工具以你的身份在临时目录中运行；HTTP
            工具不会连接真实服务，由 Aura 在本机模拟回应。
          </p>
          <ul>
            {prepared.preview.runtimes.map((runtime) => (
              <li key={runtime.tool_key}>
                {runtime.tool_key}：{directoryText(runtime.working_directory)}
              </li>
            ))}
          </ul>
          <div className="package-actions">
            <button
              className="button"
              disabled={busy}
              type="button"
              onClick={() => setPrepared(undefined)}
            >
              取消
            </button>
            <button className="button is-primary" disabled={busy} type="button" onClick={start}>
              批准并运行验证
            </button>
          </div>
        </div>
      )}
    </section>
  );
}

/** What one tool of the package is for, where it runs and reaches, and what it may touch. */
function ToolFacts({
  tool,
  directory,
}: {
  tool: CanonicalToolPackageToolV1;
  directory: PackageVersionViewV1['preview']['runtimes'][number] | undefined;
}) {
  const target = httpTarget(tool);
  const credential =
    tool.runtime.type === 'declarative_http' ? tool.runtime.request.credential_slot : undefined;
  const networked = tool.capability_requirements.some((capability) =>
    ['public_network_read', 'private_network_access', 'data_egress'].includes(capability),
  );
  const facts: [string, string][] = [
    [
      '运行',
      target === undefined
        ? `以你的身份运行程序（${directory ? directoryText(directory.working_directory) : ''}）`
        : `由 Aura 代发请求，只能访问 ${target}`,
    ],
    ...(target === undefined && networked
      ? ([['联网', '由程序自行联网，Aura 不限定地址，按终端的联网规则询问']] as [string, string][])
      : []),
    ...(credential ? ([['凭据', '需要一个允许网站包含该地址的凭据']] as [string, string][]) : []),
    [
      '能力',
      tool.capability_requirements.map((capability) => CAPABILITY_TEXT[capability]).join('、') ||
        '无',
    ],
  ];
  return (
    <section aria-label={tool.ui.display_name}>
      <GroupName name={tool.ui.display_name}>
        <code>{tool.model.canonical_name}</code>
      </GroupName>
      <p className="page-note">{tool.model.description}</p>
      <dl className="package-facts">
        {facts.map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

function ConformanceReport({ conformance }: { conformance: PackageConformanceViewV1 }) {
  if (conformance.report == null) return null;
  return (
    <table className="package-report">
      <thead>
        <tr>
          <th>工具</th>
          <th>用例</th>
          <th>结果</th>
        </tr>
      </thead>
      <tbody>
        {conformance.report.cases.map((item) => (
          <tr key={`${item.tool_key}:${item.case_name}`}>
            <td>{item.tool_key}</td>
            <td>{item.case_name}</td>
            <td>{REASON_TEXT[item.reason]}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
