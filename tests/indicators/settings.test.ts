import { describe, expect, it } from 'vitest';
import type { Bar, IndicatorPlugin } from '../../src/shared/types.js';
import { BUILTIN_EXECUTORS, builtinPlugins, STYLE_INPUT_PREFIX } from '../../src/indicators/builtins.js';
import {
  normalizeIndicatorStyles, resolveIndicatorConfiguration, resolveIndicatorInputs,
  styleInputsFromStyles, validateIndicatorInputs, validateIndicatorInput,
} from '../../src/indicators/settings.js';

function bars(count = 160): Bar[] {
  return Array.from({ length: count }, (_, i) => {
    const close = 100 + Math.sin(i / 3) * 10 + i * 0.25;
    return {
      time: 1_700_000_000_000 + i * 60_000,
      open: close - 0.5,
      high: close + 1.2,
      low: close - 1.2,
      close,
      volume: 10 + (i % 5) * 3,
    };
  });
}

const sample = bars();

function compute(id: string, inputs: Record<string, number | boolean | string>) {
  const executor = BUILTIN_EXECUTORS.find((e) => e.plugin.id === id);
  if (!executor) throw new Error(`Missing ${id}`);
  return executor.compute(sample, inputs).plots;
}

function overriddenInputValue(plugin: IndicatorPlugin, key: string, def: IndicatorPlugin['inputs'][number]) {
  if (def.type === 'boolean') return !def.default;
  if (def.type === 'number' || def.type === 'integer') {
    const min = typeof def.min === 'number' ? def.min : 1;
    const max = typeof def.max === 'number' ? def.max : 100;
    const base = typeof def.default === 'number' ? def.default : min;
    let next = base === max ? min : Math.min(max, base + 1);
    if (def.type === 'integer') next = Math.round(next);
    if (next === base) next = Math.min(max, base + 1);
    return next;
  }
  return `custom-${plugin.id}-${key}`;
}

describe('descriptor-driven indicator settings', () => {
  it('exposes every declared input of all built-ins and resolves overrides', () => {
    for (const plugin of builtinPlugins()) {
      const defaults = resolveIndicatorInputs(plugin);
      expect(Object.keys(defaults).sort()).toEqual(plugin.inputs.map((i) => i.key).sort());
      for (const def of plugin.inputs) {
        expect(defaults[def.key]).toBe(def.default);
        const next = overriddenInputValue(plugin, def.key, def);
        const resolved = resolveIndicatorInputs(plugin, { [def.key]: next });
        expect(resolved[def.key]).toBe(next);
        expect(resolveIndicatorInputs(plugin, { [def.key]: next, unknown: 999 })).toEqual(resolved);
      }
    }
  });

  it('changes computed values when any declared input of a built-in is edited', () => {
    for (const plugin of builtinPlugins()) {
      const defaults = resolveIndicatorInputs(plugin);
      const baseline = compute(plugin.id, defaults);
      for (const def of plugin.inputs) {
        const next = overriddenInputValue(plugin, def.key, def);
        if (typeof next !== 'number') continue;
        const updated = compute(plugin.id, { ...defaults, [def.key]: next });
        const differs = updated.some((plot, p) => plot.values.some((v, i) => v !== baseline[p]?.values[i])
          || (plot.values2 ?? []).some((v, i) => v !== baseline[p]?.values2?.[i]));
        expect(differs, `${plugin.id}.${def.key} should affect plots`).toBe(true);
      }
    }
  });

  it('routes every declared style override of all built-ins into plot colours or line widths', () => {
    for (const plugin of builtinPlugins()) {
      const baseline = compute(plugin.id, resolveIndicatorInputs(plugin));
      for (const style of plugin.styles) {
        const plots = compute(plugin.id, { [`${STYLE_INPUT_PREFIX}${style.key}`]: style.kind === 'width' ? '5' : '#123456' });
        expect(plots.length).toBe(baseline.length);
        if (style.kind === 'width') {
          expect(plots.some((p) => p.lineWidth === 5 && p.kind !== 'histogram'), `${plugin.id} style ${style.key}`).toBe(true);
          expect(normalizeIndicatorStyles(plugin, { [`${STYLE_INPUT_PREFIX}${style.key}`]: '5' })[style.key]).toBe('5');
        } else {
          expect(plots.some((p) => p.color === '#123456'), `${plugin.id} style ${style.key}`).toBe(true);
          expect(normalizeIndicatorStyles(plugin, { [`${STYLE_INPUT_PREFIX}${style.key}`]: '#123456' })[style.key]).toBe('#123456');
        }
      }
    }
  });

  it('resolves mixed numeric, boolean, string and colour descriptor types safely', () => {
    const plugin: IndicatorPlugin = {
      id: 'custom-meta',
      name: 'Custom metadata',
      pane: 'overlay',
      inputs: [
        { key: 'period', label: 'Period', type: 'integer', default: 14, min: 2, max: 50 },
        { key: 'scale', label: 'Scale', type: 'number', default: 1.5, min: 0.1, max: 3 },
        { key: 'enabled', label: 'Enabled', type: 'boolean', default: true },
        { key: 'source', label: 'Source', type: 'string', default: 'close' },
        { key: 'tint', label: 'Tint', type: 'color', default: '#26a69a' },
      ],
      styles: [{ key: 'line', label: 'Line', default: '#f0b90b' }],
    };
    const cfg = resolveIndicatorConfiguration(plugin, {
      period: 999,
      scale: -5,
      enabled: 'false',
      source: ' hl2 ',
      tint: 'rgb(10, 20, 30)',
      'style.line': '#abcdef',
    });
    expect(cfg.inputs).toEqual({
      period: 50, scale: 0.1, enabled: false, source: 'hl2', tint: 'rgb(10, 20, 30)',
    });
    expect(cfg.styles).toEqual({ line: '#abcdef' });
    expect(cfg.computeInputs['style.line']).toBe('#abcdef');
    expect(styleInputsFromStyles(cfg.styles)).toEqual({ 'style.line': '#abcdef' });
    expect(normalizeIndicatorStyles(plugin, { line: '#010203' })).toEqual({ line: '#010203' });
    expect(validateIndicatorInputs(plugin, cfg.computeInputs)).toBeUndefined();
  });

  it('rejects invalid numeric, integer, colour and out-of-range input values', () => {
    const plugin = builtinPlugins().find((p) => p.id === 'bollinger') as IndicatorPlugin;
    expect(validateIndicatorInput(plugin.inputs[0] as IndicatorPlugin['inputs'][number], 0)).toMatch(/>=/);
    expect(validateIndicatorInput(plugin.inputs[0] as IndicatorPlugin['inputs'][number], Number.NaN)).toMatch(/finite/);
    expect(validateIndicatorInput(
      { key: 'length', label: 'Length', type: 'integer', default: 14 },
      2.5,
    )).toMatch(/whole|integer/);
    expect(validateIndicatorInputs(plugin, { period: 20, stdDev: 2, 'style.band': 'url(evil)' })).toMatch(/colour/);
    expect(resolveIndicatorInputs(plugin, { period: Number.NaN, stdDev: Infinity })).toEqual({ period: 20, stdDev: 2 });
    expect(normalizeIndicatorStyles(plugin, { 'style.band': 'not-a-color' })).toEqual({
      basis: '#f0b90b', band: '#4f9cff', lineWidth: '2',
    });
    expect(validateIndicatorInputs(plugin, { 'style.lineWidth': '9' })).toMatch(/whole number between 1 and 6/);
    expect(validateIndicatorInputs(plugin, { 'style.lineWidth': '2.5' })).toMatch(/whole number/);
    expect(normalizeIndicatorStyles(plugin, { 'style.lineWidth': '9' })).toEqual({
      basis: '#f0b90b', band: '#4f9cff', lineWidth: '2',
    });
  });
});
