import { lookup } from 'node:dns/promises';

export const MAX_WEBHOOK_URL_LEN = 2048;

export type AddressResolver = (hostname: string) => Promise<readonly string[]>;

export interface ValidatedWebhook {
  readonly url: URL;
  /**
   * Connection-pinned IP address returned by validation. `null` only when
   * `allowLocal` is true and the host is a hostname (explicit opt-in).
   */
  readonly address: string | null;
}

/** Default resolve-then-check resolver (all A/AAAA records). */
export const defaultAddressResolver: AddressResolver = async (hostname) => {
  const results = await lookup(hostname, { all: true, verbatim: true });
  return results.map((entry) => entry.address);
};

function ipv4ToInt(ip: string): number | null {
  const parts = ip.split('.');
  if (parts.length !== 4) return null;
  let value = 0;
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    const octet = Number(part);
    if (octet > 255) return null;
    value = (value << 8) | octet;
  }
  return value >>> 0;
}

function isBlockedIpv4(value: number): boolean {
  const inRange = (base: string, prefix: number): boolean => {
    const start = ipv4ToInt(base) as number;
    const mask = prefix === 0 ? 0 : (0xffffffff << (32 - prefix)) >>> 0;
    return (value & mask) === (start & mask);
  };
  return (
    inRange('0.0.0.0', 8)          // "this network" / unspecified
    || inRange('10.0.0.0', 8)      // RFC 1918
    || inRange('100.64.0.0', 10)   // CGNAT (RFC 6598)
    || inRange('127.0.0.0', 8)     // loopback
    || inRange('169.254.0.0', 16)  // link-local
    || inRange('172.16.0.0', 12)   // RFC 1918
    || inRange('192.0.0.0', 24)    // IETF protocol assignments
    || inRange('192.0.2.0', 24)    // documentation
    || inRange('192.168.0.0', 16)  // RFC 1918
    || inRange('198.18.0.0', 15)   // benchmarking
    || inRange('198.51.100.0', 24) // documentation
    || inRange('203.0.113.0', 24)  // documentation
    || inRange('224.0.0.0', 4)     // multicast + reserved (224.0.0.0/4)
    || inRange('240.0.0.0', 4)     // reserved + broadcast
  );
}

function expandIpv6(ip: string): bigint | null {
  const zone = ip.indexOf('%');
  const raw = (zone < 0 ? ip : ip.slice(0, zone)).toLowerCase();
  const halves = raw.split('::');
  if (halves.length > 2) return null;
  const left = halves[0] === '' ? [] : (halves[0] as string).split(':');
  const right = halves.length === 2 ? (halves[1] === '' ? [] : (halves[1] as string).split(':')) : [];
  const missing = halves.length === 2 ? 8 - left.length - right.length : 0;
  if (missing < 0) return null;
  const groups = [...left, ...Array<string>(missing).fill('0'), ...right];
  if (groups.length !== 8) return null;
  let value = 0n;
  for (const group of groups) {
    if (!/^[0-9a-f]{1,4}$/.test(group)) return null;
    value = (value << 16n) | BigInt(parseInt(group, 16));
  }
  return value;
}

/** True for IPv4 or IPv6 literals (hostnames are resolved instead). */
export function isIpLiteral(ip: string): boolean {
  const trimmed = ip.trim();
  return ipv4ToInt(trimmed) !== null || expandIpv6(trimmed) !== null;
}

/** Classifies an IP literal; anything outside public unicast is blocked. */
export function isBlockedIp(ip: string): boolean {
  const trimmed = ip.trim();
  const ipv4 = ipv4ToInt(trimmed);
  if (ipv4 !== null) return isBlockedIpv4(ipv4);
  const ipv6 = expandIpv6(trimmed);
  if (ipv6 === null) return true; // unparseable literals fail closed
  const group = (index: number): number => Number((ipv6 >> BigInt((7 - index) * 16)) & 0xffffn);
  const g = [0, 1, 2, 3, 4, 5, 6, 7].map(group) as number[];
  const embeddedInLow32 = (): number => ((g[6] as number) << 16) | (g[7] as number);

  // IPv4-mapped ::ffff:a.b.c.d and IPv4-translated ::ffff:0:0:0/96.
  if (g.slice(0, 5).every((v) => v === 0) && g[5] === 0xffff) {
    return isBlockedIpv4(embeddedInLow32());
  }
  if (g.slice(0, 4).every((v) => v === 0) && g[4] === 0xffff && g[5] === 0) {
    return isBlockedIpv4(embeddedInLow32());
  }
  // Deprecated IPv4-compatible ::/96 (includes :: and ::1).
  if (g.slice(0, 6).every((v) => v === 0)) return true;
  // NAT64 well-known prefix 64:ff9b::/96.
  if (g[0] === 0x64 && g[1] === 0xff9b && g.slice(2, 6).every((v) => v === 0)) {
    return isBlockedIpv4(embeddedInLow32());
  }
  // 6to4 2002::/16 embeds the IPv4 endpoint in groups 1..2.
  if (g[0] === 0x2002) {
    return isBlockedIpv4(((g[1] as number) << 16) | (g[2] as number));
  }
  if (ipv6 === 0n) return true;                                    // ::
  if (ipv6 === 1n) return true;                                    // ::1 loopback
  if ((ipv6 >> 121n) === 0x7en) return true;                       // fc00::/7 unique local
  if ((ipv6 >> 118n) === 0x3fan) return true;                      // fe80::/10 link-local
  if ((ipv6 >> 118n) === 0x3fbn) return true;                      // fec0::/10 deprecated site-local
  if ((ipv6 >> 80n) === 0x64ff9b0001n) return true;                // 64:ff9b:1::/48 local-use NAT64 (RFC 8215)
  if ((ipv6 >> 80n) === 0x200100020000n) return true;              // 2001:2::/48 benchmarking
  if ((ipv6 >> 100n) === 0x2001001n) return true;                  // 2001:10::/28 ORCHID
  if ((ipv6 >> 100n) === 0x2001002n) return true;                  // 2001:20::/28 ORCHIDv2
  if ((ipv6 >> 96n) === 0x20010000n) return true;                  // 2001::/32 Teredo
  if ((ipv6 >> 120n) === 0xffn) return true;                       // ff00::/8 multicast
  if ((ipv6 >> 96n) === 0x20010db8n) return true;                  // 2001:db8::/32 documentation
  if ((ipv6 >> 112n) === 0x100n && (ipv6 & 0xffffffffffffffffn) === 0n) return true;   // 100::/64 discard
  return false;
}

/**
 * Validates a user-configured webhook URL against SSRF before every delivery.
 *
 * Only http/https are allowed, userinfo and credentials in URLs are rejected,
 * and unless `allowLocal` is explicitly enabled, every resolved address must be
 * public unicast (resolve-then-check). The returned `address` is pinned by the
 * sender's custom `lookup` callback so `fetch` cannot re-resolve to a private IP.
 */
export async function validateWebhookUrl(
  raw: string,
  allowLocal: boolean,
  resolver: AddressResolver = defaultAddressResolver,
): Promise<ValidatedWebhook> {
  if (typeof raw !== 'string' || raw.trim() === '') throw new Error('Empty webhook URL');
  if (raw.length > MAX_WEBHOOK_URL_LEN) throw new Error('Webhook URL exceeds length limit');
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    throw new Error('Invalid webhook URL');
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new Error('Only http and https webhook URLs are permitted');
  }
  if (url.username !== '' || url.password !== '') {
    throw new Error('Credentials in webhook URL are forbidden');
  }
  if (url.hostname === '') throw new Error('Webhook URL has no host');

  const host = url.hostname.replace(/^\[|\]$/g, '');
  if (allowLocal) {
    return { url, address: isIpLiteral(host) ? host : null };
  }
  let addresses: readonly string[];
  try {
    addresses = isIpLiteral(host) ? [host] : await resolver(host);
  } catch {
    throw new Error('Webhook host could not be resolved');
  }
  if (addresses.length === 0) throw new Error('Webhook host resolved to no addresses');
  for (const address of addresses) {
    if (isBlockedIp(address)) throw new Error('Webhook host resolves to a blocked private or local address');
  }
  return { url, address: addresses[0] as string };
}