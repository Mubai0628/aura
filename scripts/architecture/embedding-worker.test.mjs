import assert from 'node:assert/strict';
import { test } from 'node:test';
import { forbiddenNetworkDependencies, workerTreeArguments } from './embedding-worker.mjs';

test('embedding worker dependency check rejects library and build-time download paths', () => {
  const offline = 'tokenizers v0.22.2\nort feature "load-dynamic"\nlibloading v0.9.0';
  assert.deepEqual(forbiddenNetworkDependencies(offline), []);
  const forbidden = [
    'hyper v1.0.0',
    'socket2 v0.6.0',
    'native-tls v0.2.0',
    'ort-sys feature "download-binaries"',
    'windows-sys feature "Win32_Networking_WinSock"',
  ];
  assert.deepEqual(forbiddenNetworkDependencies([offline, ...forbidden].join('\n')), forbidden);
});

test('the worker listing keeps the lock file but may fetch packages a fresh checkout lacks', () => {
  assert.ok(workerTreeArguments.includes('--locked'));
  assert.ok(!workerTreeArguments.includes('--offline'));
});
