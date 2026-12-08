import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { expect, test, type ElectronApplication } from '@playwright/test';
import { launch } from './s06/harness';

const files = {
  'onnxruntime.dll': 'synthetic runtime bytes',
  'model.onnx': 'synthetic model bytes',
  'tokenizer.json': 'synthetic tokenizer bytes',
};

async function loopbackInstaller(root: string) {
  let downloads = 0;
  const paths: string[] = [];
  const server = createServer((request, response) => {
    const name = request.url?.slice(1);
    const body = name && Object.hasOwn(files, name) ? files[name as keyof typeof files] : undefined;
    if (!name || body === undefined || request.method !== 'GET') {
      response.writeHead(404).end();
      return;
    }
    paths.push(name);
    if (name === 'onnxruntime.dll') downloads++;
    response.writeHead(200, { 'Content-Length': Buffer.byteLength(body) });
    if (downloads === 1 && name === 'model.onnx') response.write(body.slice(0, 4));
    else response.end(body);
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject).listen(0, '127.0.0.1', resolve);
  });
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('loopback fixture is not listening');
  const catalog = join(root, 'embedding-catalog.json');
  await writeFile(
    catalog,
    JSON.stringify({
      version: 3,
      packages: [
        {
          id: 'loopback-model',
          title: 'Loopback Memory Model',
          version: '1',
          memory: { loaded_bytes: 425721856, peak_bytes: 513802240 },
          files: Object.entries(files).map(([path, body]) => ({
            path,
            license: path === 'onnxruntime.dll' ? 'MIT' : 'Apache-2.0',
            bytes: Buffer.byteLength(body),
            sha256: { algorithm: 'sha256', hex: createHash('sha256').update(body).digest('hex') },
            download: { url: `http://127.0.0.1:${address.port}/${path}` },
          })),
          runtime: 'onnxruntime.dll',
          model: 'model.onnx',
          tokenizer: 'tokenizer.json',
          max_tokens: 128,
          input_bytes: 384,
          dimensions: 2,
          query_prefix: '',
          note_prefix: '',
          pooling: 'mean',
          normalization: 'l2',
          quantization: 'fixture',
          runtime_version: 'fixture',
          retrieval: { minimum_cosine: 0.6, rrf_k: 60, aggregation: 'maximum' },
        },
      ],
    }),
  );
  return {
    catalog,
    paths,
    close() {
      server.closeAllConnections();
      server.close();
    },
  };
}

async function closeTestApp(app: ElectronApplication) {
  const process = app.process();
  const stop = setTimeout(() => process.kill(), 10_000).unref();
  try {
    await app.close();
  } finally {
    clearTimeout(stop);
  }
}

// eslint-disable-next-line no-empty-pattern -- Uses disposable storage and a loopback server.
test('semantic settings install, cancel, retry, rebuild and uninstall through the real bridge', async ({}) => {
  test.setTimeout(120_000);
  const root = await mkdtemp(join(tmpdir(), 'aura-memory-semantic-settings-'));
  await mkdir(join(root, 'global-memories'));
  // Vectors can be rebuilt once there is a note to have one.
  const sample = await readFile(
    resolve(import.meta.dirname, '../../../fixtures/memory/samples/project-a/facts/sunset.md'),
    'utf8',
  );
  await writeFile(
    join(root, 'global-memories/sunset.md'),
    sample
      .replace('scope: "project"', 'scope: "global"')
      .replace('status: "archived"', 'status: "active"'),
  );
  const fixture = await loopbackInstaller(root);
  try {
    const { app, page } = await launch(root, {
      AURA_MEMORY_EMBEDDING_TEST_CATALOG: fixture.catalog,
    });
    try {
      await page.getByRole('button', { name: '设置', exact: true }).click();
      await page.getByRole('button', { name: '记忆', exact: true }).click();
      // The vector model settings are a page of the drawer behind the gear.
      await page.getByRole('button', { name: '记忆设置', exact: true }).click();
      await page.getByRole('tab', { name: '向量' }).click();
      const semantic = page.getByRole('region', { name: '语义关联' });
      await expect(semantic.getByRole('radio', { name: '关闭' })).toBeChecked();
      await semantic.getByRole('radio', { name: '在线' }).check();
      await expect(semantic.getByText(/没有可选的嵌入模型/u)).toBeVisible();
      await expect(semantic.getByRole('button', { name: '保存语义关联' })).toBeDisabled();
      await semantic.getByRole('radio', { name: '本地' }).check();
      await expect(semantic.getByText('将重算向量')).toBeVisible();
      await expect(semantic.getByText('Loopback Memory Model')).toBeVisible();
      await expect(semantic.getByText(/许可证.*MIT/u)).toBeVisible();
      await semantic.getByRole('button', { name: '安装本地模型' }).click();
      await expect(semantic.getByRole('progressbar')).toBeVisible();
      await expect.poll(() => fixture.paths).toContain('model.onnx');
      await semantic.getByRole('button', { name: '取消下载' }).click();
      await expect(semantic.getByText('已取消')).toBeVisible();
      await semantic.getByRole('button', { name: '安装本地模型' }).click();
      await expect(semantic.getByText('已安装', { exact: true })).toBeVisible();
      expect(fixture.paths).toEqual([
        'onnxruntime.dll',
        'model.onnx',
        'onnxruntime.dll',
        'model.onnx',
        'tokenizer.json',
      ]);
      await semantic.getByRole('button', { name: '保存语义关联' }).click();
      await expect(semantic.getByText('将重算向量')).toBeHidden();
      await expect
        .poll(
          () =>
            page.evaluate(() => window.aura.v1.memory.invoke('memory.semantic.local.status', {})),
          { timeout: 12_000 },
        )
        .toMatchObject({
          ok: true,
          value: { state: 'failed', issue: 'memory.embedding_load_failed' },
        });
      await expect(semantic.getByText(/本地模型加载失败.*字面检索/u)).toBeVisible();
      await semantic.getByRole('button', { name: '立即重试' }).click();
      await expect(semantic.getByRole('button', { name: '立即重试' })).toBeVisible();
      const global = semantic.getByRole('group', { name: '全局记忆向量' });
      await global.getByRole('button', { name: '重建向量' }).click();
      await expect(global.getByText(/重建全局记忆.*向量/u)).toBeVisible();
      await global.getByRole('button', { name: '确认重建' }).click();
      await expect(global.getByRole('button', { name: '确认重建' })).toBeHidden();
      await semantic.getByRole('button', { name: '卸载本地模型' }).click();
      await semantic.getByRole('button', { name: '确认卸载' }).click();
      await expect(semantic.getByRole('radio', { name: '关闭' })).toBeChecked();
    } finally {
      await closeTestApp(app);
    }
  } finally {
    fixture.close();
    await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});
