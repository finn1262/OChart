/** Indicator picker model: categories, search, favorites/recents and workspace persistence. */

export const SCRIPT_CATEGORY = 'Custom / Scripts';
export const OTHER_CATEGORY = 'Other';

/** Display order of the built-in category groups. */
export const INDICATOR_CATEGORY_ORDER: readonly string[] = [
  'Moving Averages',
  'Volatility',
  'Momentum',
  'Trend',
  'Volume',
  OTHER_CATEGORY,
  SCRIPT_CATEGORY,
];

export const INDICATOR_PREFS_FILE = 'indicator-prefs.json';
export const INDICATOR_PREFS_VERSION = 1;
export const MAX_FAVORITES = 100;
export const MAX_RECENTS = 8;

export interface IndicatorPickerPlugin {
  readonly id: string;
  readonly name: string;
  readonly pane: 'overlay' | 'pane';
  readonly category?: string;
  readonly description?: string;
}

export interface IndicatorPreferences {
  readonly version: 1;
  readonly favorites: readonly string[];
  readonly recent: readonly string[];
  readonly usage: Readonly<Record<string, number>>;
}

export interface IndicatorPrefsBridge {
  readWorkspaceFile(relativePath: string): Promise<string>;
  writeWorkspaceFile(relativePath: string, content: string): Promise<void>;
}

export function defaultIndicatorPreferences(): IndicatorPreferences {
  return { version: INDICATOR_PREFS_VERSION, favorites: [], recent: [], usage: {} };
}

export function isScriptPluginId(id: string): boolean {
  return /^(script-|pine-|python-)/.test(id);
}

/** Scripts always group under Custom / Scripts; built-ins use their declared category. */
export function pluginCategory(plugin: { readonly id: string; readonly category?: string }): string {
  if (isScriptPluginId(plugin.id)) return SCRIPT_CATEGORY;
  const declared = typeof plugin.category === 'string' ? plugin.category.trim() : '';
  if (declared.length > 0) return declared;
  return OTHER_CATEGORY;
}

function uniqueIds(values: readonly unknown[], limit: number): string[] {
  const out: string[] = [];
  if (!Array.isArray(values)) return out;
  for (const value of values) {
    if (typeof value !== 'string') continue;
    const id = value.trim().slice(0, 120);
    if (id.length === 0 || out.includes(id)) continue;
    out.push(id);
    if (out.length >= limit) break;
  }
  return out;
}

/** Defensive parse of indicator-prefs.json: unknown/corrupt fields fall back to defaults. */
export function parseIndicatorPreferences(raw: unknown): IndicatorPreferences {
  let value: unknown = raw;
  if (typeof raw === 'string') {
    try {
      value = JSON.parse(raw) as unknown;
    } catch {
      return defaultIndicatorPreferences();
    }
  }
  if (!value || typeof value !== 'object' || Array.isArray(value)) return defaultIndicatorPreferences();
  const obj = value as Record<string, unknown>;
  const favorites = uniqueIds(Array.isArray(obj['favorites']) ? obj['favorites'] : [], MAX_FAVORITES);
  const recent = uniqueIds(Array.isArray(obj['recent']) ? obj['recent'] : [], MAX_RECENTS);
  const usage: Record<string, number> = {};
  const rawUsage = obj['usage'];
  if (rawUsage && typeof rawUsage === 'object' && !Array.isArray(rawUsage)) {
    let count = 0;
    for (const [key, amount] of Object.entries(rawUsage as Record<string, unknown>)) {
      if (count >= 200) break;
      if (key.trim().length === 0 || key.length > 120) continue;
      if (typeof amount !== 'number' || !Number.isFinite(amount) || amount < 0) continue;
      usage[key] = Math.min(1_000_000, Math.floor(amount));
      count++;
    }
  }
  return { version: INDICATOR_PREFS_VERSION, favorites, recent, usage };
}

export function serializeIndicatorPreferences(prefs: IndicatorPreferences): string {
  return JSON.stringify(parseIndicatorPreferences(prefs));
}

export function toggleFavorite(prefs: IndicatorPreferences, pluginId: string): IndicatorPreferences {
  const id = pluginId.trim();
  if (id.length === 0) return prefs;
  const favorites = prefs.favorites.includes(id)
    ? prefs.favorites.filter((entry) => entry !== id)
    : (prefs.favorites.length >= MAX_FAVORITES ? prefs.favorites : [...prefs.favorites, id]);
  return { ...prefs, version: INDICATOR_PREFS_VERSION, favorites };
}

export function recordUsage(prefs: IndicatorPreferences, pluginId: string): IndicatorPreferences {
  const id = pluginId.trim();
  if (id.length === 0) return prefs;
  const recent = [id, ...prefs.recent.filter((entry) => entry !== id)].slice(0, MAX_RECENTS);
  const usage = { ...prefs.usage, [id]: Math.min(1_000_000, (prefs.usage[id] ?? 0) + 1) };
  return { ...prefs, version: INDICATOR_PREFS_VERSION, recent, usage };
}

function tokens(query: string): string[] {
  return query.trim().toLowerCase().split(/\s+/).filter((token) => token.length > 0);
}

/** Matches every whitespace-separated token against id, name, category and description. */
export function matchesIndicatorQuery(plugin: IndicatorPickerPlugin, query: string): boolean {
  const needles = tokens(query);
  if (needles.length === 0) return true;
  const category = pluginCategory(plugin);
  const haystack = [plugin.id, plugin.name, category, plugin.description ?? ''].join(' ').toLowerCase();
  return needles.every((needle) => haystack.includes(needle));
}

export function filterPickerPlugins(
  plugins: readonly IndicatorPickerPlugin[],
  query: string,
): IndicatorPickerPlugin[] {
  return plugins.filter((plugin) => matchesIndicatorQuery(plugin, query));
}

export interface IndicatorPickerGroup {
  /** Stable group key: favorites, recent or the category name. */
  readonly key: string;
  readonly title: string;
  readonly plugins: readonly IndicatorPickerPlugin[];
}

function usageOf(prefs: IndicatorPreferences, id: string): number {
  return prefs.usage[id] ?? 0;
}

/** Known categories in display order, then unknown categories alphabetically; Custom / Scripts last. */
function orderedCategories(present: Iterable<string>): string[] {
  const keys = [...present];
  const known = INDICATOR_CATEGORY_ORDER.filter((category) => category !== SCRIPT_CATEGORY && keys.includes(category));
  const unknown = keys.filter((category) => !INDICATOR_CATEGORY_ORDER.includes(category)).sort();
  return [...known, ...unknown, ...(keys.includes(SCRIPT_CATEGORY) ? [SCRIPT_CATEGORY] : [])];
}

/**
 * Builds the ordered picker groups for a query.
 * With an empty query: Favorites first, then Recent (excluding favorites), then the
 * remaining plugins per category (most used first, then alphabetical).
 * While searching: matching plugins grouped by category with favorites ranked first.
 */
export function buildPickerGroups(
  plugins: readonly IndicatorPickerPlugin[],
  prefs: IndicatorPreferences,
  query = '',
): IndicatorPickerGroup[] {
  const byId = new Map(plugins.map((plugin) => [plugin.id, plugin]));
  const filtered = filterPickerPlugins(plugins, query);
  const groups: IndicatorPickerGroup[] = [];
  const searching = tokens(query).length > 0;

  if (!searching) {
    const favorites = prefs.favorites
      .map((id) => byId.get(id))
      .filter((plugin): plugin is IndicatorPickerPlugin => plugin !== undefined);
    if (favorites.length > 0) groups.push({ key: 'favorites', title: 'Favorites', plugins: favorites });

    const favoriteIds = new Set(favorites.map((plugin) => plugin.id));
    const recent = prefs.recent
      .filter((id) => !favoriteIds.has(id))
      .map((id) => byId.get(id))
      .filter((plugin): plugin is IndicatorPickerPlugin => plugin !== undefined);
    if (recent.length > 0) groups.push({ key: 'recent', title: 'Recent', plugins: recent });

    const shown = new Set([...favoriteIds, ...recent.map((plugin) => plugin.id)]);
    const remaining = filtered.filter((plugin) => !shown.has(plugin.id));
    const categories = new Map<string, IndicatorPickerPlugin[]>();
    for (const plugin of remaining) {
      const category = pluginCategory(plugin);
      const bucket = categories.get(category) ?? [];
      bucket.push(plugin);
      categories.set(category, bucket);
    }
    for (const category of orderedCategories(categories.keys())) {
      const bucket = (categories.get(category) ?? []).slice().sort((a, b) =>
        usageOf(prefs, b.id) - usageOf(prefs, a.id) || a.name.localeCompare(b.name));
      if (bucket.length > 0) {
        groups.push({ key: 'category:' + category, title: category, plugins: bucket });
      }
    }
    return groups;
  }

  const favoriteIds = new Set(prefs.favorites);
  const categories = new Map<string, IndicatorPickerPlugin[]>();
  for (const plugin of filtered) {
    const category = pluginCategory(plugin);
    const bucket = categories.get(category) ?? [];
    bucket.push(plugin);
    categories.set(category, bucket);
  }
  for (const category of orderedCategories(categories.keys())) {
    const bucket = (categories.get(category) ?? []).slice().sort((a, b) => {
      const favDelta = Number(favoriteIds.has(b.id)) - Number(favoriteIds.has(a.id));
      if (favDelta !== 0) return favDelta;
      return usageOf(prefs, b.id) - usageOf(prefs, a.id) || a.name.localeCompare(b.name);
    });
    if (bucket.length > 0) {
      groups.push({ key: 'category:' + category, title: category, plugins: bucket });
    }
  }
  return groups;
}

function defaultPrefsBridge(): IndicatorPrefsBridge | undefined {
  return typeof window !== 'undefined' && window.ochart ? window.ochart : undefined;
}

/** Workspace-backed store for favorites, recents and usage counts; never throws on corrupt/missing files. */
export class IndicatorPreferencesStore {
  private prefs: IndicatorPreferences = defaultIndicatorPreferences();
  private loading: Promise<void> | undefined;
  private writeChain: Promise<void> = Promise.resolve();
  private readonly bridge: IndicatorPrefsBridge | undefined;

  constructor(bridge: IndicatorPrefsBridge | undefined = defaultPrefsBridge()) {
    this.bridge = bridge;
  }

  get loaded(): boolean {
    return this.loading !== undefined && this.resolved;
  }

  private resolved = false;

  load(): Promise<void> {
    if (!this.loading) {
      this.loading = this.read();
    }
    return this.loading;
  }

  private async read(): Promise<void> {
    if (!this.bridge) {
      this.resolved = true;
      return;
    }
    try {
      const raw = await this.bridge.readWorkspaceFile(INDICATOR_PREFS_FILE);
      this.prefs = parseIndicatorPreferences(raw);
    } catch {
      // Missing on first launch or unreadable: start from defaults rather than failing the dialog.
      this.prefs = defaultIndicatorPreferences();
    }
    this.resolved = true;
  }

  snapshot(): IndicatorPreferences {
    return this.prefs;
  }

  isFavorite(pluginId: string): boolean {
    return this.prefs.favorites.includes(pluginId);
  }

  async toggleFavorite(pluginId: string): Promise<IndicatorPreferences> {
    await this.load();
    this.prefs = toggleFavorite(this.prefs, pluginId);
    this.scheduleWrite();
    return this.prefs;
  }

  async recordUse(pluginId: string): Promise<IndicatorPreferences> {
    await this.load();
    this.prefs = recordUsage(this.prefs, pluginId);
    this.scheduleWrite();
    return this.prefs;
  }

  private scheduleWrite(): void {
    if (!this.bridge) return;
    const payload = serializeIndicatorPreferences(this.prefs);
    const bridge = this.bridge;
    this.writeChain = this.writeChain
      .then(() => bridge.writeWorkspaceFile(INDICATOR_PREFS_FILE, payload))
      .catch(() => undefined);
  }

  /** Resolves once all queued preference writes have settled (used by tests and shutdown). */
  flush(): Promise<void> {
    return this.writeChain;
  }
}
