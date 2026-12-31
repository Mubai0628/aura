import { randomUUID } from 'node:crypto';
import { webOrigin, isPrivacyId, type SiteAccount } from '../../../shared/browser-privacy.js';
import { LocalRecord, SerialWork, type UserProtection } from '../local-record.js';

export interface Login {
  origin: string;
  username: string;
  password: string;
}
type Entry = Login & { id: string };
interface Book {
  accounts: Entry[];
  blocked: string[];
}
const name = 'saved-accounts.v1';
const maxAccounts = 500;
const https = (value: unknown): value is string =>
  typeof value === 'string' && value.startsWith('https://') && webOrigin(value) === value;

export function validLogin(input: Login) {
  return (
    https(input.origin) &&
    typeof input.username === 'string' &&
    input.username.trim().length > 0 &&
    input.username.length <= 320 &&
    !/[\p{Cc}\p{Cf}]/u.test(input.username) &&
    typeof input.password === 'string' &&
    input.password.length > 0 &&
    input.password.length <= 4096
  );
}

export function masked(username: string): string {
  const at = username.lastIndexOf('@');
  const letters = Array.from(at > 0 ? username.slice(0, at) : username);
  return (
    (letters.length > 1 ? letters[0]! : '') +
    '•••' +
    (letters.length > 3 ? letters.at(-1)! : '') +
    (at > 0 ? username.slice(at) : '')
  );
}

function check(value: unknown): Book {
  const book = value as Book;
  if (
    !book ||
    !Array.isArray(book.accounts) ||
    !Array.isArray(book.blocked) ||
    book.accounts.length > maxAccounts ||
    book.blocked.length > maxAccounts ||
    !book.accounts.every((a) => a && validLogin(a) && isPrivacyId(a.id)) ||
    !book.blocked.every(https) ||
    new Set(book.accounts.map((a) => a.id)).size !== book.accounts.length
  )
    throw Error('browser.invalid_account_store');
  return book;
}

/** The decrypted book only lives for one serialized action. Failed writes keep the last good book. */
export class AccountBook {
  readonly #file: LocalRecord;
  readonly #queue = new SerialWork();
  constructor(root: string, seal: UserProtection) {
    this.#file = new LocalRecord(root, seal);
  }
  async #read(): Promise<Book> {
    const value = await this.#file.get(name);
    return value === undefined ? { accounts: [], blocked: [] } : check(value);
  }
  settled() {
    return this.#queue.settled();
  }
  list() {
    return this.#queue.run(async () => {
      const { accounts, blocked } = await this.#read();
      return {
        accounts: accounts.map(({ origin, username, id }): SiteAccount => ({
          origin,
          id,
          label: masked(username),
        })),
        blocked,
      };
    });
  }
  match({ origin, username, password }: Login) {
    return this.#queue.run(async () => {
      const book = await this.#read();
      if (book.blocked.includes(origin)) return 'ignore';
      const account = book.accounts.find((a) => a.origin === origin && a.username === username);
      return account === undefined ? 'new' : account.password === password ? 'ignore' : 'update';
    });
  }
  get(origin: string, id: string): Promise<Login> {
    return this.#queue.run(async () => {
      const account = (await this.#read()).accounts.find((a) => a.id === id && a.origin === origin);
      if (!account) throw Error('browser.account_unavailable');
      return { origin, username: account.username, password: account.password };
    });
  }
  #change(mutate: (book: Book) => void, permitted: () => boolean = () => true) {
    return this.#queue.run(async () => {
      const book = await this.#read();
      mutate(book);
      if (!permitted()) throw Error('browser.account_expired');
      await this.#file.put(name, check(book), permitted);
    });
  }
  save(candidate: Login, permitted?: () => boolean) {
    return this.#change((book) => {
      if (!validLogin(candidate) || book.blocked.includes(candidate.origin))
        throw Error('browser.no_login');
      const { origin, username, password } = candidate;
      const entry = book.accounts.find((a) => a.origin === origin && a.username === username);
      if (entry) entry.password = password;
      else book.accounts.push({ origin, username, password, id: randomUUID() });
    }, permitted);
  }
  delete(id: string) {
    return this.#change((book) => {
      const found = book.accounts.findIndex((a) => a.id === id);
      if (found === -1) throw Error('browser.account_unavailable');
      book.accounts.splice(found, 1);
    });
  }
  block(origin: string, blocked: boolean, permitted?: () => boolean) {
    return this.#change((book) => {
      if (!https(origin)) throw Error('browser.invalid_origin');
      book.blocked = book.blocked.filter((site) => site !== origin);
      if (blocked) book.blocked.push(origin);
    }, permitted);
  }
}
