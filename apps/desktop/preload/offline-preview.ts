import { ipcRenderer } from 'electron';
import {
  PREVIEW_CHANNEL,
  PREVIEW_LIMIT,
  isPreviewUrl,
  type PreviewResult,
} from '../shared/offline-preview.js';
export async function offlinePreview(html: string): Promise<PreviewResult> {
  if (typeof html === 'string' && html.length <= PREVIEW_LIMIT) {
    const result: unknown = await ipcRenderer.invoke(PREVIEW_CHANNEL, html).catch(() => undefined);
    if (result && typeof result === 'object' && 'ok' in result) {
      if (
        result.ok === true &&
        'url' in result &&
        typeof result.url === 'string' &&
        isPreviewUrl(result.url)
      )
        return { ok: true, url: result.url };
      if (result.ok === false && 'message' in result && typeof result.message === 'string')
        return { ok: false, message: result.message };
    }
  }
  return { ok: false, message: '无法打开离线预览，请检查页面大小或重试。' };
}
