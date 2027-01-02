import { afterEach, describe, expect, it } from 'vitest';
import type { IndicatorInputs, IndicatorPlugin, IndicatorStyles } from '../../src/shared/types.js';
import { BUILTIN_EXECUTORS, builtinPlugins } from '../../src/indicators/builtins.js';
import {
  createIndicatorSettingsEditor, openIndicatorSettingsDialog,
} from '../../src/ui/indicator-dialog.js';

class FakeElement {
  readonly children: FakeElement[] = [];
  readonly attributes = new Map<string, string>();
  readonly dataset: Record<string, string> = {};
  readonly listeners = new Map<string, (() => void)[]>();
  className = '';
  textContent = '';
  innerHTML = '';
  type = '';
  value = '';
  checked = false;
  min = '';
  max = '';
  step = '';
  placeholder = '';
  title = '';
  hidden = false;

  constructor(readonly tagName: string) {}

  setAttribute(name: string, value: string): void { this.attributes.set(name, value); }
  getAttribute(name: string): string | undefined { return this.attributes.get(name); }

  appendChild(child: FakeElement): FakeElement {
    this.children.push(child);
    return child;
  }
  append(...nodes: FakeElement[]): void { this.children.push(...nodes); }

  addEventListener(kind: string, listener: () => void): void {
    const list = this.listeners.get(kind) ?? [];
    list.push(listener);
    this.listeners.set(kind, list);
  }
  click(): void {
    for (const listener of this.listeners.get('click') ?? []) listener();
  }
  input(): void {
    for (const listener of this.listeners.get('input') ?? []) listener();
  }

  descendant(predicate: (node: FakeElement) => boolean): FakeElement | undefined {
    for (const child of this.children) {
      if (predicate(child)) return child;
      const found = child.descendant(predicate);
      if (found) return found;
    }
    return undefined;
  }
  descendants(predicate: (node: FakeElement) => boolean): FakeElement[] {
    const out: FakeElement[] = [];
    for (const child of this.children) {
      if (predicate(child)) out.push(child);
      out.push(...child.descendants(predicate));
    }
    return out;
  }
}

const originalDocument = (globalThis as { document?: unknown }).document;
afterEach(() => {
  if (originalDocument === undefined) delete (globalThis as { document?: unknown }).document;
  else (globalThis as { document?: unknown }).document = originalDocument;
});

function installDom(): void {
  (globalThis as { document?: unknown }).document = {
    createElement: (tag: string) => new FakeElement(tag.toUpperCase()),
  };
}

function control(editor: ReturnType<typeof createIndicatorSettingsEditor>, key: string): FakeElement {
  const row = editor.element.descendants((n) => n.dataset['fieldKey'] === key)[0];
  if (!row) throw new Error(`Missing control ${key}`);
  const inputs = row.descendants((n) => n.tagName === 'INPUT');
  const input = key.startsWith('style.') ? inputs[inputs.length - 1] : inputs[0];
  if (!input) throw new Error(`Missing input for ${key}`);
  return input;
}

function pickerFor(editor: ReturnType<typeof createIndicatorSettingsEditor>, key: string): FakeElement {
  const row = editor.element.descendants((n) => n.dataset['fieldKey'] === key)[0];
  const input = row?.descendants((n) => n.tagName === 'INPUT' && n.type === 'color')[0];
  if (!input) throw new Error(`Missing colour picker for ${key}`);
  return input;
}

function clickButton(editor: ReturnType<typeof createIndicatorSettingsEditor>, label: string): void {
  const button = editor.element.descendants((n) =>
    n.tagName === 'BUTTON' && n.children.some((c) => c.textContent === label))[0];
  if (!button) throw new Error(`Missing button ${label}`);
  button.click();
}

describe('descriptor-driven indicator settings editor', () => {
  it('renders every declared input and style for all built-ins', () => {
    installDom();
    for (const plugin of builtinPlugins()) {
      const editor = createIndicatorSettingsEditor({ plugin, onSave: () => undefined });
      const fields = editor.element.descendants((n) => n.dataset['fieldKey'] !== undefined);
      expect(fields.length).toBe(plugin.inputs.length + plugin.styles.length);
      for (const def of plugin.inputs) {
        const input = control(editor, def.key);
        expect(input.value).toBe(String(def.default));
        if (def.min !== undefined) expect(input.min).toBe(String(def.min));
      }
      for (const def of plugin.styles) {
        expect(control(editor, `style.${def.key}`).value).toBe(def.default);
      }
      expect(editor.validate()).toBeUndefined();
    }
  });

  it('emits validated IndicatorInputs and style overrides that reach plot colours', () => {
    installDom();
    const plugin = builtinPlugins().find((p) => p.id === 'macd') as IndicatorPlugin;
    let saved: IndicatorInputs = {};
    let styles: IndicatorStyles = {};
    const editor = createIndicatorSettingsEditor({ plugin, onSave: (i, s) => { saved = i; styles = s; } });

    control(editor, 'fast').value = '8';
    control(editor, 'slow').value = '21';
    control(editor, 'signal').value = '5';
    pickerFor(editor, 'style.macd').value = '#ff0000';
    pickerFor(editor, 'style.macd').input();
    control(editor, 'style.histogram').value = 'rgb(10, 20, 30)';

    clickButton(editor, 'Save indicator');
    expect(saved).toMatchObject({
      fast: 8, slow: 21, signal: 5,
      'style.macd': '#ff0000',
      'style.histogram': 'rgb(10, 20, 30)',
    });
    expect(styles['macd']).toBe('#ff0000');
    expect(styles['histogram']).toBe('rgb(10, 20, 30)');
    const plots = BUILTIN_EXECUTORS.find((e) => e.plugin.id === 'macd')?.compute(
      Array.from({ length: 30 }, (_, i) => ({
        time: 1_700_000_000_000 + i * 60_000,
        open: 100 + i, high: 101 + i, low: 99 + i, close: 100 + i, volume: 10,
      })),
      saved,
    ).plots ?? [];
    expect(plots.find((p) => p.id === 'macd')?.color).toBe('#ff0000');
    expect(plots.find((p) => p.id === 'macd-histogram')?.color).toBe('rgb(10, 20, 30)');
    expect(plots[0]?.name).toBe('MACD 8/21');
  });

  it('blocks invalid values, validates mixed script descriptors and supports reset/cancel', () => {
    installDom();
    const plugin: IndicatorPlugin = {
      id: 'script-mixed', name: 'Mixed', pane: 'overlay',
      inputs: [
        { key: 'period', label: 'Length', type: 'integer', default: 5, min: 1, max: 20 },
        { key: 'enabled', label: 'Enabled', type: 'boolean', default: true },
        { key: 'mode', label: 'Mode', type: 'string', default: 'close' },
        { key: 'tint', label: 'Tint', type: 'color', default: '#26a69a' },
      ],
      styles: [{ key: 'line', label: 'Line', default: '#f0b90b' }],
    };
    let saved = false;
    let canceled = false;
    let reset = false;
    const editor = createIndicatorSettingsEditor({
      plugin,
      onSave: () => { saved = true; },
      onCancel: () => { canceled = true; },
      onReset: () => { reset = true; },
    });

    control(editor, 'period').value = '999';
    clickButton(editor, 'Save indicator');
    expect(saved).toBe(false);
    expect(editor.element.descendants((n) => n.className === 'ochart-form-error')[0]?.textContent).toMatch(/<= 20/);

    clickButton(editor, 'Reset');
    expect(reset).toBe(true);
    expect(control(editor, 'period').value).toBe('5');
    control(editor, 'enabled').checked = false;
    control(editor, 'mode').value = 'hl2';
    control(editor, 'style.line').value = '#abcdef';
    expect(editor.readInputs()).toMatchObject({
      period: 5, enabled: false, mode: 'hl2', tint: '#26a69a', 'style.line': '#abcdef',
    });
    clickButton(editor, 'Save indicator');
    expect(saved).toBe(true);
    clickButton(editor, 'Cancel');
    expect(canceled).toBe(true);
  });

  it('preserves bare study.styles colour overrides when editing an existing study', () => {
    installDom();
    const plugin = builtinPlugins().find((p) => p.id === 'sma') as IndicatorPlugin;
    let saved: IndicatorInputs = {};
    let styles: IndicatorStyles = {};
    const editor = createIndicatorSettingsEditor({
      plugin,
      initialInputs: { period: 9, line: '#ff0000' },
      onSave: (inputs, nextStyles) => { saved = inputs; styles = nextStyles; },
    });
    expect(control(editor, 'period').value).toBe('9');
    expect(control(editor, 'style.line').value).toBe('#ff0000');
    clickButton(editor, 'Save indicator');
    expect(saved).toMatchObject({ period: 9, 'style.line': '#ff0000' });
    expect(styles).toEqual({ line: '#ff0000', lineWidth: '2' });
    const plots = BUILTIN_EXECUTORS.find((e) => e.plugin.id === 'sma')?.compute(
      Array.from({ length: 12 }, (_, i) => ({
        time: 1_700_000_000_000 + i * 60_000,
        open: 100 + i, high: 101 + i, low: 99 + i, close: 100 + i, volume: 10,
      })),
      saved,
    ).plots ?? [];
    expect(plots[0]?.color).toBe('#ff0000');
  });

  it('renders line-width style controls without a colour picker and validates 1..6', () => {
    installDom();
    const plugin = builtinPlugins().find((p) => p.id === 'bollinger') as IndicatorPlugin;
    let saved: IndicatorInputs = {};
    let styles: IndicatorStyles = {};
    const editor = createIndicatorSettingsEditor({ plugin, onSave: (i, s) => { saved = i; styles = s; } });
    const widthRow = editor.element.descendants((n) => n.dataset['fieldKey'] === 'style.lineWidth')[0];
    expect(widthRow).toBeDefined();
    expect(widthRow?.descendants((n) => n.type === 'color').length).toBe(0);
    const widthInput = control(editor, 'style.lineWidth');
    expect(widthInput.type).toBe('number');
    expect(widthInput.value).toBe('2');
    expect(widthInput.min).toBe('1');
    expect(widthInput.max).toBe('6');

    widthInput.value = '9';
    clickButton(editor, 'Save indicator');
    expect(editor.element.descendants((n) => n.className === 'ochart-form-error')[0]?.textContent).toMatch(/whole number between 1 and 6/);
    expect(Object.keys(saved)).toEqual([]);
    widthInput.value = '2.5';
    clickButton(editor, 'Save indicator');
    expect(Object.keys(saved)).toEqual([]);
    widthInput.value = '4';
    pickerFor(editor, 'style.band').value = '#00ff88';
    pickerFor(editor, 'style.band').input();
    clickButton(editor, 'Save indicator');
    expect(saved).toMatchObject({ period: 20, stdDev: 2, 'style.band': '#00ff88', 'style.lineWidth': '4' });
    expect(styles).toEqual({ basis: '#f0b90b', band: '#00ff88', lineWidth: '4' });
    const plots = BUILTIN_EXECUTORS.find((e) => e.plugin.id === 'bollinger')?.compute(
      Array.from({ length: 30 }, (_, i) => ({
        time: 1_700_000_000_000 + i * 60_000, open: 100 + i, high: 101 + i, low: 99 + i, close: 100 + i, volume: 10,
      })),
      saved,
    ).plots ?? [];
    expect(plots.every((p) => p.lineWidth === 4)).toBe(true);
  });

  it('renders and edits script-declared mixed inputs and styles including pane metadata', () => {
    installDom();
    const plugin: IndicatorPlugin = {
      id: 'script-javascript-demo', name: 'Demo Script', pane: 'pane',
      inputs: [
        { key: 'period', label: 'Length', type: 'integer', default: 5, min: 1, max: 50 },
        { key: 'smooth', label: 'Smooth', type: 'boolean', default: true },
        { key: 'mode', label: 'Mode', type: 'string', default: 'close' },
      ],
      styles: [{ key: 'line', label: 'Line color', default: '#2dd4bf' }],
    };
    let savedInputs: IndicatorInputs = {};
    let savedStyles: IndicatorStyles = {};
    const editor = createIndicatorSettingsEditor({
      plugin,
      initialInputs: { period: 9, 'style.line': '#ff0000' },
      onSave: (i, s) => { savedInputs = i; savedStyles = s; },
    });
    expect(editor.element.descendants((n) => n.className === 'ochart-muted' && n.textContent === 'Oscillator pane').length).toBe(1);
    expect(control(editor, 'period').value).toBe('9');
    expect(control(editor, 'period').step).toBe('1');
    expect(control(editor, 'smooth').checked).toBe(true);
    control(editor, 'smooth').checked = false;
    control(editor, 'mode').value = 'hl2';
    expect(editor.readInputs()).toMatchObject({ period: 9, smooth: false, mode: 'hl2', 'style.line': '#ff0000' });
    control(editor, 'period').value = '51';
    expect(editor.validate()).toMatch(/<= 50/);
    control(editor, 'period').value = '12';
    clickButton(editor, 'Save indicator');
    expect(savedInputs).toMatchObject({ period: 12, smooth: false, mode: 'hl2', 'style.line': '#ff0000' });
    expect(savedStyles).toEqual({ line: '#ff0000' });
  });

  it('opens inside a DialogLayer-compatible host and closes on save', () => {
    installDom();
    const plugin = builtinPlugins().find((p) => p.id === 'rsi') as IndicatorPlugin;
    let closed = 0;
    let received: IndicatorInputs = {};
    const host = {
      open(_title: string, body: HTMLElement) {
        expect(body).toBeDefined();
        return { close: () => { closed++; } };
      },
    };
    const dialog = openIndicatorSettingsDialog(host, plugin, { period: 7, 'style.line': '#123456' }, (inputs) => {
      received = inputs;
    });
    expect(control(dialog.editor, 'period').value).toBe('7');
    expect(control(dialog.editor, 'style.line').value).toBe('#123456');
    clickButton(dialog.editor, 'Save indicator');
    expect(received).toMatchObject({ period: 7, 'style.line': '#123456' });
    expect(closed).toBe(1);
  });
});
