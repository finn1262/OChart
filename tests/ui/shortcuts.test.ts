import { describe, expect, it } from 'vitest';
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
});
