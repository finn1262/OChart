import type { SymbolInfo } from '../shared/types.js';

/** Deterministic, exact-first ranking for the O-Chart symbol search popup. */

const SEPARATORS = /[-/:_]+/;

export function rankSymbols(
  catalog: readonly SymbolInfo[],
  query: string,
  limit = 30,
): readonly SymbolInfo[] {
  const max = Number.isFinite(limit) ? Math.max(0, Math.floor(limit)) : 0;
  const q = query.trim().toUpperCase();
  if (q.length === 0) return catalog.slice(0, max);

  const parts = q.split(SEPARATORS).filter((part) => part.length > 0);
  const base = parts[0] ?? q;
  const quote = parts.length > 1 ? parts.slice(1).join('') : '';

  const scored: { item: SymbolInfo; score: number; index: number }[] = [];
  catalog.forEach((item, index) => {
    const symbol = item.symbol.toUpperCase();
    const description = item.description.toUpperCase();
    const venue = item.venue.toUpperCase();
    let score = 0;
    if (symbol === q) score = 1000;
    else if (quote.length === 0 && symbol === base) score = 960;
    else if (symbol.startsWith(q)) score = 820;
    else if (description.startsWith(q)) score = 660;
    else if (symbol.includes(q)) score = 520;
    else if (description.includes(q)) score = 360;
    else if (venue.includes(q)) score = 140;

    if (quote.length > 0) {
      const symbolParts = symbol.split(SEPARATORS).filter((part) => part.length > 0);
      if (symbolParts.length >= 2 &&
          symbolParts[0] === base &&
          symbolParts.slice(1).join('') === quote) {
        score = Math.max(score, 980);
      } else if (symbol.includes(base) && symbol.includes(quote)) {
        score = Math.max(score, 720);
      }
    }
    if (score > 0) scored.push({ item, score, index });
  });

  scored.sort((a, b) =>
    b.score - a.score ||
    a.item.symbol.length - b.item.symbol.length ||
    a.index - b.index ||
    a.item.symbol.localeCompare(b.item.symbol) ||
    a.item.venue.localeCompare(b.item.venue));
  return scored.slice(0, max).map((entry) => entry.item);
}

/** Merge a live catalog with the offline fallback, deduping by symbol + venue. */
export function mergeCatalog(
  primary: readonly SymbolInfo[],
  fallback: readonly SymbolInfo[],
): readonly SymbolInfo[] {
  const seen = new Set<string>();
  const merged: SymbolInfo[] = [];
  for (const item of [...primary, ...fallback]) {
    const key = item.symbol.toUpperCase() + '@' + item.venue.toUpperCase();
    if (seen.has(key)) continue;
    seen.add(key);
    merged.push(item);
  }
  return merged;
}
