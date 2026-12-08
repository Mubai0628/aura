import { Fact } from './ApprovalFact';

/** Header values that authenticate a caller; their names stay visible, their values never do. */
const SENSITIVE_HEADERS = new Set([
  'authorization',
  'proxy-authorization',
  'cookie',
  'cookie2',
  'set-cookie',
  'x-api-key',
  'api-key',
  'x-auth-token',
  'x-access-token',
]);
const BODY_PREVIEW_CHARS = 2000;

interface RequestFacts {
  method: string;
  url?: string;
  query?: string;
  headers: { name: string; value: string }[];
  body?: { text: string; total: number };
  credential?: string;
}

function bodyText(body: unknown): string | undefined {
  if (typeof body !== 'object' || body === null) return undefined;
  const value = body as Record<string, unknown>;
  if (value.kind === 'text' && typeof value.text === 'string') return value.text;
  if (value.kind === 'json') return JSON.stringify(value.value ?? null, null, 2);
  return undefined;
}

/** What the request really sends, read from the model action Core froze for this approval. */
function requestFacts(kind: string, action: Record<string, unknown>): RequestFacts {
  const method =
    kind === 'http.request' && typeof action.method === 'string'
      ? action.method.toUpperCase()
      : 'GET';
  const headers = Array.isArray(action.headers)
    ? action.headers.flatMap((header: unknown) => {
        if (typeof header !== 'object' || header === null) return [];
        const { name, value } = header as Record<string, unknown>;
        if (typeof name !== 'string' || typeof value !== 'string') return [];
        return [
          { name, value: SENSITIVE_HEADERS.has(name.trim().toLowerCase()) ? '（已隐藏）' : value },
        ];
      })
    : [];
  const body = bodyText(action.body);
  return {
    method,
    headers,
    ...(typeof action.url === 'string' ? { url: action.url } : {}),
    ...(kind === 'web.search' && typeof action.query === 'string' ? { query: action.query } : {}),
    ...(body === undefined
      ? {}
      : { body: { text: body.slice(0, BODY_PREVIEW_CHARS), total: body.length } }),
    ...(typeof action.credential === 'string' ? { credential: action.credential } : {}),
  };
}

/** The request as it is sent; the values that sign in stay hidden. */
export function NetworkRequestFacts({
  kind,
  action,
}: {
  kind: string;
  action: Record<string, unknown>;
}) {
  const facts = requestFacts(kind, action);
  return (
    <>
      <Fact name="方法">{facts.method}</Fact>
      <Fact wide name="完整地址">
        {facts.url}
      </Fact>
      <Fact wide name="搜索">
        {facts.query}
      </Fact>
      {facts.headers.length ? (
        <Fact wide name="请求头">
          <ul>
            {facts.headers.map((header, index) => (
              <li key={`${index}:${header.name}`}>
                {header.name}: {header.value}
              </li>
            ))}
          </ul>
        </Fact>
      ) : null}
      {facts.body ? (
        <Fact wide name="正文">
          <pre>{facts.body.text}</pre>
          {facts.body.total > facts.body.text.length ? (
            <span>
              共 {facts.body.total} 个字符，这里是前 {BODY_PREVIEW_CHARS} 个
            </span>
          ) : null}
        </Fact>
      ) : null}
      {facts.credential === undefined ? null : (
        <Fact wide name="请求凭据">
          「{facts.credential}」，密钥由 Aura 在发送时加入
        </Fact>
      )}
    </>
  );
}
