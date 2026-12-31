import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { externalCapabilities, externalTargets, workspaceTargets } from './approval-facts';
import { ApprovalPanel } from './ApprovalPanel';
import { approvalDetails } from './approval-test';

/**
 * The approval the panel reads, exactly as Core freezes it: the external object it
 * classified, the reach of the authorization, and the capabilities the operation asks for.
 */
function view(resources: unknown[], capabilities: string[]): ExecutionApprovalView {
  return {
    approval: {
      approval_id: 'apr_1',
      revision: '1',
      state: 'pending',
      requested_at: '2026-09-25T00:00:00Z',
      expires_at: '2026-09-25T00:05:00Z',
      allowed_decisions: ['allow_once', 'deny'],
      scope: {
        lifetime: { lifetime: 'once', operation_id: 'op_1' },
        profile: 'balanced',
        operation_fingerprint: 'hash',
        backend_requirement: { allowed_classes: ['core_broker'], guarantees: [] },
      },
    },
    operation: {
      content: {
        action_kind: 'fs.list',
        action: { path: 'notes' },
        capabilities,
        resources,
      },
    },
    backend: { id: 'core-broker', class: 'core_broker', guarantees: [] },
    reasons: [],
  } as unknown as ExecutionApprovalView;
}

beforeEach(() => {
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        getAgentApproval: async () => ({ ok: true, value: view([], []) }),
        resolveAgentApproval: async () => ({ ok: true, value: {} }),
      },
    },
  });
});
afterEach(cleanup);

/** The deadline reads as the user's local time beside the answers; the exact instant stays on the
 * element. */
function deadlineShown() {
  const time = document.querySelector('.dock-card-answers time');
  expect(time?.getAttribute('datetime')).toBe('2026-09-25T00:05:00Z');
  expect(time?.textContent).not.toContain('T00:05');
  expect(time?.parentElement?.textContent).toMatch(/ 前有效$/u);
}

const directory = {
  scope_kind: 'external_path',
  canonical_path: { display: 'C:\\outside\\notes' },
  identity: null,
  directory: true,
  recursive: false,
};
const file = {
  scope_kind: 'external_path',
  canonical_path: { display: 'C:\\outside\\notes\\a.txt' },
  identity: null,
  recursive: false,
};
const sensitive = {
  scope_kind: 'sensitive_user_path',
  canonical_path: { display: 'C:\\Users\\review\\.ssh' },
};

test('an external target is reported with the reach Core decided', () => {
  const targets = externalTargets(view([directory], ['external_file_read']) as never);
  expect(targets).toEqual([
    {
      display: 'C:\\outside\\notes',
      scope: '该目录及直接子项（不含更深层内容）',
      kind: 'ordinary',
    },
  ]);
  expect(externalTargets(view([file], ['external_file_read']) as never)[0]?.scope).toBe(
    '仅该对象（不含其下内容）',
  );
  const deeper = externalTargets(
    view([{ ...directory, recursive: true }], ['external_file_read']) as never,
  );
  expect(deeper[0]?.scope).toBe('该目录及其下内容');
});

test('a protected location is named as such, not as an ordinary file', () => {
  const targets = externalTargets(view([sensitive], ['external_file_read']) as never);
  expect(targets).toEqual([
    { display: 'C:\\Users\\review\\.ssh', scope: '敏感数据位置', kind: 'sensitive' },
  ]);
});

test('a target reads as Windows writes it, without the long-path prefix', () => {
  const long = { ...file, canonical_path: { display: String.raw`\\?\C:\outside\a.txt` } };
  const targets = externalTargets(view([long], ['external_file_read']) as never);
  expect(targets[0]?.display).toBe(String.raw`C:\outside\a.txt`);
});

test('only the external capabilities the operation asked for are named', () => {
  expect(
    externalCapabilities(
      view(
        [directory],
        ['external_file_read', 'external_file_write', 'workspace_file_read'],
      ) as never,
    ),
  ).toEqual(['读取外部文件', '写入外部文件']);
  expect(externalCapabilities(view([directory], ['workspace_file_read']) as never)).toEqual([]);
});

test('the panel shows the target, the capabilities and the lifetime without an editor', async () => {
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        getAgentApproval: async () => ({
          ok: true,
          value: view([directory], ['external_file_write']),
        }),
        resolveAgentApproval: async () => ({ ok: true, value: {} }),
      },
    },
  });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  expect(await screen.findByText(/C:\\outside\\notes/)).toBeTruthy();
  expect(screen.getByText(/该目录及直接子项（不含更深层内容）/)).toBeTruthy();
  expect(screen.getByText('写入外部文件')).toBeTruthy();
  deadlineShown();
  // Core decides the scope; the dialog reports it and offers no field to widen it.
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('spinbutton')).toBeNull();
});

const workspaceFile = {
  scope_kind: 'workspace_path',
  workspace_id: 'ws_1',
  canonical_relative_path: 'notes/denied.txt',
};

/**
 * A workspace write approval is the ordinary case the lower modes now reach.
 *
 * The confirmed semantics let a ReadOnly session approve writing one named target without
 * changing its mode, which means this dialog is no longer only ever about external objects.
 * The counter-example this guards is the one the change could have introduced: an approval
 * that offers `allow_session` while naming only an internal spelling the user cannot judge.
 */
test('a workspace approval names its target in the user words', () => {
  expect(workspaceTargets(view([workspaceFile], ['workspace_file_write']) as never)).toEqual([
    { display: 'notes/denied.txt', scope: '' },
  ]);
  // The root is the workspace.
  expect(
    workspaceTargets(
      view(
        [{ scope_kind: 'workspace_root', workspace_id: 'ws_1' }],
        ['workspace_file_read'],
      ) as never,
    ),
  ).toEqual([{ display: '工作区根目录', scope: '具体操作范围见本次参数' }]);
});

test('the panel renders a workspace approval as a real request, not a JSON blob', async () => {
  Object.defineProperty(window, 'aura', {
    configurable: true,
    value: {
      v1: {
        getAgentApproval: async () => ({
          ok: true,
          value: view([workspaceFile], ['workspace_file_write']),
        }),
        resolveAgentApproval: async () => ({ ok: true, value: {} }),
      },
    },
  });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  expect((await screen.findByText('notes/denied.txt')).tagName).toBe('CODE');
  deadlineShown();
  const facts = await approvalDetails();
  expect(facts.目标).toBe('notes/denied.txt');
  expect(facts.能力).toBe('修改工作区文件');
  expect(facts.本会话允许).toBeUndefined();
});

test('S06 F1 file Session consent describes persistence and the full write scope', async () => {
  const value = view([workspaceFile], ['workspace_file_write']);
  value.approval.allowed_decisions = ['allow_once', 'allow_session', 'deny'];
  Object.assign(window.aura.v1, { getAgentApproval: async () => ({ ok: true, value }) });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  const { 本会话允许: covers } = await approvalDetails();
  expect(covers).toContain('重启和换权限后仍有效');
  expect(covers).toContain('新建、覆盖、删除和改名');
  expect(covers).toContain('被其他程序替换后要重新批准');
  expect(covers).toContain('在 Aura 编辑器里保存不影响');
  expect(covers).toContain('不含联网');
});

test('S07 a download asking only for network does not promise a file session answer', async () => {
  const value = view([workspaceFile], ['ordinary_network', 'workspace_file_create']);
  Object.assign(value, { requested_capabilities: ['ordinary_network'] });
  value.approval.allowed_decisions = ['allow_once', 'allow_session', 'deny'];
  Object.assign(value.operation.content, {
    action_kind: 'http.download',
    action: { url: 'http://127.0.0.1:8080/file', path: 'notes/denied.txt' },
  });
  Object.assign(window.aura.v1, { getAgentApproval: async () => ({ ok: true, value }) });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  const facts = await approvalDetails();
  expect(facts.本会话允许).toContain('普通网络工具的所有网站');
  expect(facts.本会话允许).not.toContain('改名');
});

test('one line says what, on what and why; the rest waits behind 详情', async () => {
  const explained = view(
    [workspaceFile, { ...workspaceFile, canonical_relative_path: 'b.txt' }],
    ['workspace_file_write'],
  ) as unknown as { operation: { content: Record<string, unknown> } };
  explained.operation.content.purpose = '写入项目说明';
  explained.operation.content.action_kind = 'fs.write';
  Object.assign(window.aura.v1, {
    getAgentApproval: async () => ({ ok: true, value: explained }),
  });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  const purpose = await screen.findByText('写入项目说明');
  const line = within(purpose.closest('header')!);
  expect(line.getByText('写入文件')).toBeTruthy();
  expect(line.getByText('notes/denied.txt')).toBeTruthy();
  expect(line.getByText('等 2 个')).toBeTruthy();
  expect(screen.queryByLabelText('审批详情')).toBeNull();
  // The call's arguments are named facts, never a JSON dump.
  const facts = await approvalDetails();
  expect(Object.keys(facts)).toEqual(['回退', '目标', '能力', '执行', '隔离']);
  expect(facts.回退).toContain('有完整记录的文本改动');
  await userEvent.click(screen.getByRole('button', { name: '详情', expanded: true }));
  expect(screen.queryByLabelText('审批详情')).toBeNull();
  expect(screen.getByRole('button', { name: '仅此一次' }).className).toContain('is-primary');
  expect(screen.getByRole('button', { name: '拒绝' }).className).toContain('is-danger');
});

test('the line beside the answers says what the answer under the pointer covers', async () => {
  const user = userEvent.setup();
  const value = view([workspaceFile], ['workspace_file_write']);
  value.approval.allowed_decisions = ['allow_once', 'allow_session', 'allow_workspace', 'deny'];
  Object.assign(window.aura.v1, { getAgentApproval: async () => ({ ok: true, value }) });
  render(<ApprovalPanel sessionId="session" approvalId="apr_1" onChanged={() => {}} />);
  const says = async (name: string) => {
    const answer = await screen.findByRole('button', { name });
    await user.hover(answer);
    const shown = document.querySelector('.approval-says .is-other')?.textContent;
    expect(answer.getAttribute('aria-description')).toBe(shown);
    return shown;
  };
  expect(await says('仅此一次')).toBe('只放行这一次');
  expect(await says('本会话允许')).toBe('可新建、覆盖、删除、改名它，会话删除时失效');
  expect(await says('本工作区允许')).toBe('同样的范围，本工作区的会话都适用');
  expect(await says('拒绝')).toBe('不执行，模型会知道你拒绝了');
  await user.unhover(screen.getByRole('button', { name: '拒绝' }));
  expect(document.querySelector('.approval-says .is-other')).toBeNull();
});
