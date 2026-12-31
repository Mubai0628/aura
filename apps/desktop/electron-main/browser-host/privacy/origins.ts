import { getDomain } from 'tldts';
import { webOrigin } from '../../../shared/browser-privacy.js';

export function siteDomain(origin: string) {
  if (webOrigin(origin) !== origin) throw Error('browser.invalid_origin');
  const host = new URL(origin).hostname;
  return getDomain(host, { allowPrivateDomains: true }) ?? host;
}

export function sharingOrigins(origin: string, items: Iterable<string>): string[] {
  const domain = siteDomain(origin);
  const affected = new Set([origin]);
  for (const site of items)
    if (webOrigin(site) === site && siteDomain(site) === domain) affected.add(site);
  return Array.from(affected).sort();
}
