import { useState } from 'react';
import type {
  PackageImportDiagnosticV1,
  PackageSummaryV1,
  PackageVersionViewV1,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { PageAlert, Tile } from '../ui/SettingsPage';
import { SmallDialog } from '../ui/SmallDialog';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { Ask } from '../ui/Wipe';
import { PackageInstalled } from './PackageInstalled';
import { PackageVersionReview } from './PackageVersionReview';
import { STATE_TEXT } from './package-text';
import { usePackages } from './usePackages';
import './tool-packages.css';

type Change = 'disable' | 'enable' | 'revoke' | 'uninstall';

const CHANGES: Readonly<Record<Change, { ask: string; yes: string; about: string }>> = {
  disable: {
    ask: '停用',
    yes: '停用',
    about:
      '停用后，新的会话轮次看不到这个包的工具，已发出但未开始的调用会被拒绝；正在运行的调用允许跑完。各会话对这个包的“本会话允许”同时撤销，重新启用后会再次询问。',
  },
  enable: {
    ask: '启用',
    yes: '启用',
    about: '启用后，模型在新的会话轮次可以使用这个包的工具。',
  },
  revoke: {
    ask: '撤销信任',
    yes: '撤销信任',
    about:
      '撤销信任后这个包的工具不能再运行，也会被停用，各会话对它的“本会话允许”同时撤销；要再次使用需重新验证并安装。正在运行的调用允许跑完。',
  },
  uninstall: {
    ask: '卸载',
    yes: '卸载',
    about:
      '卸载会移除这个包的所有版本、设置和凭据绑定，并撤销各会话对它的“本会话允许”；没有运行中的调用再使用的内容会立即删除。已保存的凭据本身不会删除。',
  },
};

/** Tool packages, one line each: a switch, and a dialog for a package's versions and tools. */
export function ToolPackages() {
  const { list, listError, load, message, busy, call, act } = usePackages();
  const [review, setReview] = useState<PackageVersionViewV1>();
  const [diagnostics, setDiagnostics] = useState<PackageImportDiagnosticV1[]>();
  const [selected, setSelected] = useState<PackageSummaryV1['package_id']>();
  const [asked, setAsked] = useState<{ id: PackageSummaryV1['package_id']; change: Change }>();

  const importFrom = (command: 'packages.import_directory' | 'packages.import_archive') =>
    void act(async () => {
      setDiagnostics(undefined);
      const outcome = await call(command, {});
      if (outcome === undefined || outcome.type === 'cancelled') return outcome;
      if (outcome.type === 'rejected') setDiagnostics(outcome.diagnostics);
      else {
        setReview(outcome.view);
        setSelected(outcome.view.preview.version.package_id);
      }
      return outcome;
    });
  const show = (summary: PackageSummaryV1, fingerprint: string) => {
    const found = summary.versions.find(
      ({ version }) => version.package_fingerprint.hex === fingerprint,
    );
    if (found === undefined) return setReview(undefined);
    void act(async () => {
      const view = await call('packages.version.get', {
        package_id: found.version.package_id,
        package_version: found.version.package_version,
        package_fingerprint: found.version.package_fingerprint,
      });
      setReview(view);
      return view;
    });
  };
  const open = (summary: PackageSummaryV1) => {
    setReview(undefined);
    setSelected(summary.package_id);
    const newest = summary.versions[0]?.version.package_fingerprint.hex;
    if (summary.installed == null && newest) show(summary, newest);
  };
  const apply = (summary: PackageSummaryV1, change: Change) =>
    void act(async () => {
      setAsked(undefined);
      const base = {
        package_id: summary.package_id,
        expected_package_revision: summary.revision,
      };
      if (change === 'revoke') return call('packages.revoke_trust', base);
      if (change === 'uninstall') {
        const done = await call('packages.uninstall', base);
        if (done !== undefined) setSelected(undefined);
        return done;
      }
      return call('packages.set_enabled', { ...base, enabled: change === 'enable' });
    });
  const ask = (summary: PackageSummaryV1, change: Change = 'disable') => (
    <Ask
      about={CHANGES[change].about}
      busy={busy}
      question={`${CHANGES[change].ask} ${summary.display_name}？`}
      tone={change === 'enable' ? 'ink' : 'danger'}
      yes={CHANGES[change].yes}
      onNo={() => setAsked(undefined)}
      onYes={() => apply(summary, change)}
    />
  );

  const current = list?.packages.find((item) => item.package_id === selected);
  const reviewed = review?.preview.version.package_fingerprint.hex;
  return (
    <Tile
      name="工具包"
      count={list?.packages.length}
      actions={
        <>
          <Stone
            disabled={busy}
            label="导入工具包 ZIP"
            tip="导入 ZIP"
            onClick={() => importFrom('packages.import_archive')}
          >
            <AppIcon name="import" />
          </Stone>
          <Stone
            disabled={busy}
            label="导入工具包文件夹"
            tip="导入文件夹"
            onClick={() => importFrom('packages.import_directory')}
          >
            <AppIcon name="plus" />
          </Stone>
        </>
      }
    >
      {message && current === undefined ? <PageAlert>{message}</PageAlert> : null}
      {diagnostics === undefined ? null : (
        <ul aria-label="导入问题" className="package-problems" role="alert">
          {diagnostics.map((item, index) => (
            <li key={index}>
              {item.message}
              {item.location.type === 'manifest' && item.location.line != null
                ? `（清单第 ${item.location.line} 行${item.location.field ? `，${item.location.field}` : ''}）`
                : ''}
            </li>
          ))}
        </ul>
      )}
      {list === undefined && listError !== undefined ? (
        <PageAlert>
          {listError}
          <button className="button" type="button" onClick={() => void load()}>
            重试
          </button>
        </PageAlert>
      ) : null}
      {list?.packages.length ? (
        <Items label="工具包">
          {list.packages.map((item) => {
            const { installed } = item;
            const change = asked?.id === item.package_id ? asked.change : undefined;
            return (
              <Item
                key={item.package_id}
                actions={
                  <Stone
                    disabled={busy}
                    label={`管理 ${item.display_name}`}
                    tip="管理"
                    onClick={() => open(item)}
                  >
                    <AppIcon name="settings" />
                  </Stone>
                }
                ask={ask(item, change)}
                asking={change !== undefined && current === undefined}
                code
                lead={
                  <ToggleSwitch
                    checked={installed?.enabled === true && installed.trusted}
                    disabled={busy || !installed?.trusted}
                    label={`启用 ${item.display_name}`}
                    onCheckedChange={(on) =>
                      setAsked({ id: item.package_id, change: on ? 'enable' : 'disable' })
                    }
                  />
                }
                name={item.display_name}
                tags={
                  installed?.trusted ? (
                    <span className="setting-value">{installed.version.package_version}</span>
                  ) : (
                    <i className="tag" data-tone="warning">
                      {installed == null ? '未安装' : '已撤销信任'}
                    </i>
                  )
                }
                value={item.package_key}
              />
            );
          })}
        </Items>
      ) : list && diagnostics === undefined ? (
        <p>还没有工具包</p>
      ) : null}
      {current === undefined ? null : (
        <SmallDialog
          named
          actions={
            <>
              {current.versions.length > (current.installed == null ? 1 : 0) ? (
                <select
                  aria-label="版本"
                  className="small-field"
                  disabled={busy}
                  value={reviewed ?? 'installed'}
                  onChange={(event) => show(current, event.target.value)}
                >
                  {current.installed == null ? null : <option value="installed">已安装</option>}
                  {current.versions.map(({ version, conformance }) => (
                    <option
                      key={version.package_fingerprint.hex}
                      value={version.package_fingerprint.hex}
                    >
                      {version.package_version} · {STATE_TEXT[conformance]}
                    </option>
                  ))}
                </select>
              ) : null}
              {current.installed?.trusted ? (
                <Stone
                  disabled={busy}
                  label={`撤销信任 ${current.display_name}`}
                  side="below"
                  tip="撤销信任"
                  onClick={() => setAsked({ id: current.package_id, change: 'revoke' })}
                >
                  <AppIcon name="shield" />
                </Stone>
              ) : null}
              {current.installed == null ? null : (
                <Stone
                  disabled={busy}
                  label={`卸载 ${current.display_name}`}
                  side="below"
                  tip="卸载"
                  onClick={() => setAsked({ id: current.package_id, change: 'uninstall' })}
                >
                  <ToolIcon name="trash" />
                </Stone>
              )}
            </>
          }
          ask={ask(current, asked?.change)}
          asking={asked?.id === current.package_id}
          className="package-dialog"
          title={current.display_name}
          onClose={() => {
            setAsked(undefined);
            setReview(undefined);
            setSelected(undefined);
          }}
        >
          {message ? <p role="alert">{message}</p> : null}
          {review ? (
            <PackageVersionReview
              key={`${reviewed}:${review.preview.version.revision}`}
              act={act}
              busy={busy}
              call={call}
              view={review}
              onInstalled={() => setReview(undefined)}
            />
          ) : (
            <PackageInstalled act={act} busy={busy} call={call} summary={current} />
          )}
        </SmallDialog>
      )}
    </Tile>
  );
}
