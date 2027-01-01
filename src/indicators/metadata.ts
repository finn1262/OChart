import type { IndicatorInputDef, IndicatorStyleDef, ScriptLanguage, ScriptModule } from '../shared/types.js';

const INPUT_TYPES = new Set(['number', 'integer', 'boolean', 'string', 'color']);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Normalize a literal `STUDY` / `defineStudy` metadata object into a ScriptModule. */
export function normalizeScriptMetadata(
  raw: unknown,
  defaults: { readonly name: string; readonly language: ScriptLanguage; readonly id: string },
): ScriptModule {
  const obj = isRecord(raw) ? raw : {};
  const name = typeof obj['name'] === 'string' && obj['name'].trim().length > 0
    ? obj['name'].trim().slice(0, 80)
    : defaults.name;
  const pane = obj['pane'] === 'overlay' ? 'overlay' : 'pane';
  const inputs: IndicatorInputDef[] = [];
  const styles: IndicatorStyleDef[] = [];
  if (Array.isArray(obj['inputs'])) {
    for (const entry of obj['inputs'].slice(0, 32)) {
      if (!isRecord(entry) || typeof entry['key'] !== 'string' || typeof entry['label'] !== 'string') continue;
      const type = typeof entry['type'] === 'string' && INPUT_TYPES.has(entry['type']) ? entry['type'] : 'number';
      const def = entry['default'];
      if (typeof def !== 'number' && typeof def !== 'boolean' && typeof def !== 'string') continue;
      inputs.push({
        key: entry['key'].slice(0, 64),
        label: entry['label'].slice(0, 80),
        type: type as IndicatorInputDef['type'],
        default: def,
        ...(typeof entry['min'] === 'number' && Number.isFinite(entry['min']) ? { min: entry['min'] } : {}),
        ...(typeof entry['max'] === 'number' && Number.isFinite(entry['max']) ? { max: entry['max'] } : {}),
      });
    }
  }
  if (Array.isArray(obj['styles'])) {
    for (const entry of obj['styles'].slice(0, 32)) {
      if (!isRecord(entry) || typeof entry['key'] !== 'string' || typeof entry['label'] !== 'string' || typeof entry['default'] !== 'string') continue;
      styles.push({ key: entry['key'].slice(0, 64), label: entry['label'].slice(0, 80), default: entry['default'].slice(0, 64) });
    }
  }
  return { id: defaults.id, language: defaults.language, name, inputs, styles, pane };
}

export function fnv1a(text: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, '0');
}
