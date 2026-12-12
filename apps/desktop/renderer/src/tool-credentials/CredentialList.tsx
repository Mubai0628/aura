import { usePendingSetting } from '../ui/setting-drafts';
import { useState, useRef } from 'react';
import type {
  CredentialId,
  ToolCredentialAuthorityRecordV1,
  ToolCredentialManagementTargetV1,
  ToolCredentialStateV1,
} from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Item, Items } from '../ui/Items';
import { Stone } from '../ui/Stone';
import { ToggleSwitch } from '../ui/ToggleSwitch';
import { Ask } from '../ui/Wipe';
import { allowedOrigins } from './allowed-origins';
import { useToolCredentials } from './useToolCredentials';
import './tool-credentials.css';

const STATES: Readonly<Record<ToolCredentialStateV1, string | undefined>> = {
  configured: undefined,
  suspended: '已暂停',
  revoked: '已清除',
  recovery_required: '需要恢复',
};

type Editing = { readonly id: CredentialId; readonly what: 'key' | 'sites' | 'clear' };

/** Bytes of a typed key; the field is emptied as they are taken. */
const taken = (form: HTMLFormElement): Uint8Array => {
  const field = form.elements.namedItem('key') as HTMLInputElement;
  const bytes = new TextEncoder().encode(field.value);
  field.value = '';
  return bytes;
};

/**
 * The keys one tool may send, one line each: a switch for the one it uses, the sites it may go
 * to, and changing its key or sites or clearing it. A typed key is never shown or kept.
 */
export function CredentialList({
  target,
  bound,
  site,
  disabled,
  onUse,
  onStop,
}: {
  target: ToolCredentialManagementTargetV1;
  /** The one the tool uses; one whose key changed since has to be switched on again. */
  bound:
    | { readonly credential_id: CredentialId; readonly credential_revision: string }
    | null
    | undefined;
  /** The address a key has to allow before this tool can use it. */
  site?: string | undefined;
  disabled: boolean;
  onUse: (record: ToolCredentialAuthorityRecordV1) => void;
  onStop: () => void;
}) {
  const control = useToolCredentials(target);
  const [editing, setEditing] = useState<Editing>();
  const [wrong, setWrong] = useState<string>();
  const [name, setName] = useState('');
  const [typed, setTyped] = useState(false);
  const locked = disabled || control.busy;
  const closed = locked || control.unknown;

  const sitesOf = (form: HTMLFormElement): string[] | undefined => {
    try {
      const sites = allowedOrigins((form.elements.namedItem('sites') as HTMLInputElement).value);
      setWrong(undefined);
      return sites;
    } catch (error) {
      setWrong(error instanceof Error ? error.message : '允许网站的格式不对。');
      return undefined;
    }
  };
  const creating = useRef<HTMLFormElement>(null);
  const changing = useRef<HTMLFormElement>(null);
  const add = async () => {
    const form = creating.current;
    if (!form || closed || !typed || !name.trim()) return false;
    const sites = sitesOf(form);
    if (sites === undefined) return false;
    const bytes = taken(form);
    setTyped(false);
    if (await control.create(name, bytes, sites)) {
      setName('');
      form.reset();
      return true;
    }
    return false;
  };
  const edit = async () => {
    const form = changing.current;
    const record = control.list?.credentials.find((item) => item.credential_id === editing?.id);
    if (!record || !form || closed) return false;
    if (editing?.what === 'sites') {
      const sites = sitesOf(form);
      if (sites === undefined || !(await control.origins(record, sites))) return false;
    } else {
      const bytes = taken(form);
      if (!bytes.length || !(await control.change(record, 'rotate', bytes))) return false;
    }
    setEditing(undefined);
    return true;
  };
  const editedSite = (form: HTMLFormElement | null) => {
    const sites = form?.elements.namedItem('sites') as HTMLInputElement | null;
    return !!sites && sites.value !== sites.defaultValue;
  };
  usePendingSetting({
    name: '新工具凭据',
    busy: control.busy,
    dirty: () => !!name || typed || editedSite(creating.current),
    save: add,
    blocked: closed || !typed || !name.trim() ? '请检查凭据名称和密钥。' : undefined,
  });
  usePendingSetting({
    name: '工具凭据',
    busy: control.busy,
    dirty: () =>
      editedSite(changing.current) ||
      !!(changing.current?.elements.namedItem('key') as HTMLInputElement | null)?.value,
    save: edit,
    blocked: control.unknown ? '请先确认上次凭据操作的结果。' : undefined,
  });
  const open = (id: CredentialId, what: Editing['what']) => {
    setWrong(undefined);
    setEditing((now) => (now?.id === id && now.what === what ? undefined : { id, what }));
  };

  return (
    <section aria-busy={control.busy} aria-label="凭据" className="credentials">
      {control.list?.credentials.length ? (
        <Items label="凭据">
          {control.list.credentials.map((record) => {
            const id = record.credential_id;
            const sites = record.allowed_origins ?? [];
            const pending = control.list?.pending_credential_ids.includes(id) ?? false;
            const same = bound?.credential_id === id;
            const used = same && bound?.credential_revision === record.credential_revision;
            const fits = site === undefined || sites.includes(site);
            const state = pending ? '需要恢复' : STATES[record.state];
            const asked = editing?.id === id ? editing.what : undefined;
            return (
              <Item
                key={id}
                actions={
                  pending || record.state === 'recovery_required' ? (
                    <Stone
                      disabled={locked}
                      label={`恢复 ${record.display_name}`}
                      tip="恢复"
                      onClick={() => void control.change(record, 'recover')}
                    >
                      <AppIcon name="refresh" />
                    </Stone>
                  ) : (
                    <>
                      <Stone
                        aria-expanded={asked === 'sites'}
                        disabled={closed}
                        label={`修改 ${record.display_name} 的允许网站`}
                        tip="允许网站"
                        onClick={() => open(id, 'sites')}
                      >
                        <AppIcon name="browser" />
                      </Stone>
                      <Stone
                        aria-expanded={asked === 'key'}
                        disabled={closed}
                        label={`更换 ${record.display_name} 的密钥`}
                        tip="更换密钥"
                        onClick={() => open(id, 'key')}
                      >
                        <ToolIcon name="pencil" />
                      </Stone>
                      <Stone
                        disabled={closed || record.state === 'revoked'}
                        label={`清除 ${record.display_name} 的密钥`}
                        tip="清除密钥"
                        onClick={() => open(id, 'clear')}
                      >
                        <AppIcon name="eraser" />
                      </Stone>
                    </>
                  )
                }
                ask={
                  <Ask
                    about="使用它的工具将不能再发送它；其他凭据不变。"
                    question={`清除 ${record.display_name} 的密钥？`}
                    yes="清除密钥"
                    onNo={() => setEditing(undefined)}
                    onYes={() => {
                      setEditing(undefined);
                      void control.change(record, 'clear');
                    }}
                  />
                }
                asking={asked === 'clear'}
                code
                lead={
                  <ToggleSwitch
                    checked={used}
                    disabled={
                      closed || pending || (!used && (record.state !== 'configured' || !fits))
                    }
                    label={`使用 ${record.display_name}`}
                    onCheckedChange={(on) => (on ? onUse(record) : onStop())}
                  />
                }
                name={record.display_name}
                tags={
                  state || (same && !used) ? (
                    <i className="tag" data-tone="warning">
                      {state ?? '密钥已更换'}
                    </i>
                  ) : undefined
                }
                value={sites.join('、') || '没有允许的网站'}
              >
                {asked === 'key' || asked === 'sites' ? (
                  <form
                    className="setting-row"
                    ref={changing}
                    onSubmit={(event) => {
                      event.preventDefault();
                      void edit();
                    }}
                  >
                    {asked === 'key' ? (
                      <input
                        aria-label={`${record.display_name} 的新密钥`}
                        autoComplete="off"
                        autoFocus
                        className="line-field"
                        name="key"
                        placeholder="新密钥"
                        type="password"
                      />
                    ) : (
                      <input
                        aria-label={`${record.display_name} 的允许网站`}
                        autoComplete="off"
                        autoFocus
                        className="line-field"
                        defaultValue={sites.join(' ')}
                        name="sites"
                        placeholder="https://api.example.com，多个用空格隔开"
                        spellCheck={false}
                      />
                    )}
                    <Stone disabled={closed} label="保存" submit tone="ink">
                      <AppIcon name="check" />
                    </Stone>
                    <Stone label="取消" onClick={() => setEditing(undefined)}>
                      <AppIcon name="close" />
                    </Stone>
                  </form>
                ) : null}
              </Item>
            );
          })}
        </Items>
      ) : null}
      <form
        className="setting-row credential-new"
        ref={creating}
        onSubmit={(event) => {
          event.preventDefault();
          void add();
        }}
      >
        <input
          aria-label="名称"
          autoComplete="off"
          className="line-field"
          disabled={closed}
          maxLength={120}
          placeholder="新凭据的名称"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
        <input
          aria-label="密钥"
          autoComplete="off"
          className="line-field"
          disabled={closed}
          name="key"
          placeholder="密钥"
          type="password"
          onChange={(event) => setTyped(event.target.value.trim() !== '')}
        />
        <input
          aria-label="允许网站"
          autoComplete="off"
          className="line-field"
          defaultValue={site}
          disabled={closed}
          name="sites"
          placeholder="https://api.example.com"
          spellCheck={false}
          title="密钥只发往这些网站，协议和端口也要一致；多个用空格隔开。"
        />
        <Stone disabled={closed || !typed || !name.trim()} label="添加凭据" submit tip="添加">
          <AppIcon name="plus" />
        </Stone>
        <Stone
          disabled={locked}
          label="重新读取凭据"
          tip="重新读取"
          onClick={() => void control.refresh()}
        >
          <AppIcon name="refresh" />
        </Stone>
      </form>
      {wrong ? <p role="alert">{wrong}</p> : null}
      {control.message ? (
        <p role="status">
          {control.message}
          {control.unknown ? (
            <button
              className="button"
              disabled={locked}
              type="button"
              onClick={() => void control.confirm()}
            >
              检查结果
            </button>
          ) : null}
        </p>
      ) : null}
    </section>
  );
}
