import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, test } from 'vitest';
import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { NetworkApprovalFacts } from './NetworkApprovalFacts';
afterEach(cleanup);
test('approval describes independent download permissions and hides sensitive query values', () => {
  const view = {
    approval: { allowed_decisions: ['allow_once', 'allow_session', 'deny'] },
    requested_capabilities: ['workspace_file_write'],
    operation: {
      content: {
        capabilities: ['ordinary_network', 'workspace_file_write'],
        action_kind: 'http.download',
        action: {
          url: 'https://example.com/a?token=hidden-secret',
          path: 'result.bin',
          overwrite: true,
        },
      },
    },
  } as ExecutionApprovalView;
  render(<NetworkApprovalFacts view={view} />);
  expect(screen.getByText('https://example.com/a?（查询参数已隐藏）')).toBeTruthy();
  expect(screen.getByText('https://example.com/a?token=hidden-secret')).toBeTruthy();
  expect(screen.getByText(/联网批准不含写文件/u)).toBeTruthy();
  expect(screen.getByText('result.bin · 可覆盖已有文件')).toBeTruthy();
  expect(document.body.textContent).not.toContain('所有网站');
  expect(screen.getByText('已经批准过，这次只确认文件目标')).toBeTruthy();
});
test('a network question explains the all-destination session answer', () => {
  const view = {
    approval: { allowed_decisions: ['allow_once', 'allow_session', 'deny'] },
    requested_capabilities: ['ordinary_network'],
    operation: {
      content: {
        capabilities: ['ordinary_network'],
        action_kind: 'http.request',
        action: { url: 'http://127.0.0.1:8080/api' },
      },
    },
  } as ExecutionApprovalView;
  render(<NetworkApprovalFacts view={view} />);
  expect(screen.getByText(/普通网络工具的所有网站/u)).toBeTruthy();
  expect(document.body.textContent).not.toContain('这次只确认文件目标');
});
test('a public https approval names the local proxy it will use', () => {
  const view = {
    approval: { allowed_decisions: ['allow_once', 'allow_session', 'deny'] },
    network_proxy_notice: '访问公网地址时将经本机代理 127.0.0.1:10808（SOCKS5）发出',
    requested_capabilities: ['ordinary_network'],
    operation: {
      content: {
        capabilities: ['ordinary_network'],
        action_kind: 'http.request',
        action: { url: 'https://example.com/a' },
      },
    },
  } as ExecutionApprovalView;
  render(<NetworkApprovalFacts view={view} />);
  expect(screen.getByText('访问公网地址时将经本机代理 127.0.0.1:10808（SOCKS5）发出')).toBeTruthy();
});
