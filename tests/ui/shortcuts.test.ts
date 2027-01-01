import { describe, expect, it } from 'vitest';
import { DRAWING_TOOLS } from '../../src/chart/drawings.js';
import {
  SHORTCUT_BINDINGS, SHORTCUT_TO_TOOL, formatShortcut, matchesShortcut, parseShortcut, resolveAction,
  type KeyEventLike,
} from '../../src/ui/shortcuts.js';

function key(key: string, mods: Partial<Omit<KeyEventLike, 'key'>> = {}): KeyEventLike {
  return { key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods };
}

describe('shortcut parsing and resolution', () => {
  it('parses and formats modifier combinations', () => {
    expect(parseShortcut('Ctrl+Shift+Z')).toEqual({ ctrl: true, alt: false, shift: true, meta: false, key: 'z' });
    expect(formatShortcut({ ctrl: true, alt: true, shift: false, meta: false, key: 'r' })).toBe('Ctrl+Alt+R');
    expect(parseShortcut('Ctrl+')).toBeNull();
    expect(parseShortcut('Ctrl+Bogus+Z')).toBeNull();
  });

  it('requires exact modifier matches', () => {
    expect(matchesShortcut(key('k', { ctrlKey: true }), 'Ctrl+K')).toBe(true);
    expect(matchesShortcut(key('K', { ctrlKey: true }), 'Ctrl+K')).toBe(true);
    expect(matchesShortcut(key('k', { ctrlKey: true, shiftKey: true }), 'Ctrl+K')).toBe(false);
    expect(matchesShortcut(key('r', { altKey: true, shiftKey: true }), 'Alt+Shift+R')).toBe(true);
  });

  it('resolves chart and drawing actions', () => {
    expect(resolveAction(key('k', { ctrlKey: true }))).toBe('symbol-search');
    expect(resolveAction(key('s', { ctrlKey: true }))).toBe('save-layout');
    expect(resolveAction(key('z', { ctrlKey: true }))).toBe('undo');
    expect(resolveAction(key('y', { ctrlKey: true }))).toBe('redo');
    expect(resolveAction(key('Z', { ctrlKey: true, shiftKey: true }))).toBe('redo');
    expect(resolveAction(key('/'))).toBe('indicators');
    expect(resolveAction(key('Escape'))).toBe('escape');
    expect(resolveAction(key('Delete'))).toBe('delete');
    expect(resolveAction(key('t', { altKey: true }))).toBe('tool-trendline');
    expect(resolveAction(key('R', { altKey: true, shiftKey: true }))).toBe('tool-rectangle');
    expect(resolveAction(key('x'))).toBeNull();
  });

  it('maps every shortcut action to valid bindings and drawing tools to rails', () => {
    for (const [action, combos] of Object.entries(SHORTCUT_BINDINGS)) {
      expect(combos.length, action).toBeGreaterThan(0);
      for (const combo of combos) expect(parseShortcut(combo), combo).not.toBeNull();
    }
    for (const tool of Object.values(SHORTCUT_TO_TOOL)) expect(typeof tool).toBe('string');
  });

  it('aligns every tool shortcut with the canonical DRAWING_TOOLS list', () => {
    const canonical = new Set<string>(DRAWING_TOOLS);
    const mapped = Object.values(SHORTCUT_TO_TOOL);
    expect(mapped.length).toBe(DRAWING_TOOLS.length);
    expect(new Set(mapped)).toEqual(canonical);
    for (const tool of DRAWING_TOOLS) {
      expect(resolveAction(key('t', { altKey: true }))).not.toBeNull();
      const action = Object.entries(SHORTCUT_TO_TOOL).find(([, id]) => id === tool)?.[0];
      expect(action, tool).toBeDefined();
      expect(SHORTCUT_BINDINGS[action!]?.length, tool).toBeGreaterThan(0);
    }
    expect(SHORTCUT_TO_TOOL['tool-hline']).toBe('horizontal-line');
    expect(SHORTCUT_TO_TOOL['tool-long']).toBe('long-position');
    expect(Object.values(SHORTCUT_TO_TOOL)).not.toContain('hline');
  });

  it('resolves TradingView-style core chart shortcuts', () => {
    expect(resolveAction(key('0', { altKey: true }))).toBe('reset-scales');
    expect(resolveAction(key('g', { ctrlKey: true, altKey: true }))).toBe('toggle-grid');
    expect(resolveAction(key('y', { ctrlKey: true, altKey: true }))).toBe('toggle-sync');
    expect(resolveAction(key('x', { ctrlKey: true, altKey: true }))).toBe('crosshair-magnet');
    expect(resolveAction(key('h', { altKey: true }))).toBe('tool-hline');
    expect(SHORTCUT_TO_TOOL[resolveAction(key('h', { altKey: true }))!]).toBe('horizontal-line');
  });
});
