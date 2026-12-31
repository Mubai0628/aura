import { webOrigin } from '../../../shared/browser-privacy.js';

// Keep a short set of ordinary list filters. Never retain form data, arbitrary search text,
// redirection targets, capability URLs, user info, fragments or signed requests.
const values = new Map([
  ['page', /^\d{1,6}$/u],
  ['limit', /^\d{1,3}$/u],
  ['offset', /^\d{1,7}$/u],
  ['sort', /^(?:asc|desc|name|time|date|created|updated|title)$/iu],
  ['order', /^(?:asc|desc)$/iu],
  [
    'status',
    /^(?:all|open|closed|pending|done|active|review|unread|read|waiting|已完成|待复核|待处理|全部)$/iu,
  ],
  [
    'filter',
    /^(?:all|open|closed|pending|done|active|review|unread|read|waiting|已完成|待复核|待处理|全部)$/iu,
  ],
  ['lang', /^[a-z]{2}(?:-[a-z]{2,4})?$/iu],
  ['view', /^(?:list|grid|table|detail|board|compact|cards)$/iu],
]);
const effect =
  /(?:^|[\s/_.-])(?:sign[-_]?out|log[-_]?(?:in|out)|signin|auth(?:orize)?|oauth\d*|callback|sso|register|token|reset|magic|one[-_]?time|password|key|api|verify|activate|withdraw|payment|pay|purchase|checkout|order|transfer|upload|download|export|delete|remove|unsubscribe|subscribe|send|invite|redeem|grant|allow|revoke|accept|create|new|edit|update|append|submit|post|apply|set|save|execute|change|sync|install|run|trigger|clear|publish|start|cancel|share|confirm|approve|退出|登录|确认|支付|提交|删除)(?=$|[\s/_.-])/iu;
export function safeReopen(value: string, method: string | undefined): string | undefined {
  if (method !== 'GET' || value.length > 1536 || !webOrigin(value)) return undefined;
  try {
    const url = new URL(value);
    if (url.hash || url.host.length > 255 || value.includes('#')) return undefined;
    const path = decodeURIComponent(url.pathname);
    if (
      effect.test(path) ||
      path.length > 512 ||
      /[^\p{L}\p{N}\-._/]|[\da-f]{20}|[\w-]{32}|\d{12}/iu.test(path)
    )
      return undefined;
    if (url.search.length > 240 || url.searchParams.size > 5) return undefined;
    for (const key of url.searchParams.keys()) {
      const fields = url.searchParams.getAll(key);
      if (fields.length !== 1 || !values.get(key)?.test(fields[0]!)) return undefined;
    }
    return url.href;
  } catch {
    return undefined;
  }
}

export function rememberablePath(path: string) {
  return (
    path.length <= 1024 &&
    /[.](?:html?|xhtml)$/iu.test(path) &&
    !/[\\:#?]/u.test(path) &&
    !path.split('/').some((p) => !p || p === '.' || p === '..')
  );
}
