import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { IndicatorPlugin, StudyInstance } from '../../src/shared/types.js';
import { builtinPlugins } from '../../src/indicators/builtins.js';
import {
  INDICATOR_PREFS_FILE, IndicatorPreferencesStore, type IndicatorPrefsBridge,
} from '../../src/indicators/picker.js';
import { openIndicatorManagerDialog, type IndicatorManagerOptions } from '../../src/ui/indicator-dialog.js';

/* ---------- minimal DOM stand-in for running the dialog logic in Node ---------- */

class FakeNode {
  readonly children: FakeNode[] = [];
  readonly attributes = new Map<string, string>();
  readonly dataset: Record<string, string> = {};
  readonly listeners = new Map<string, ((event: FakeEvent) => void)[]>();
  parent: FakeNode | null = null;
  ownerDocument: FakeDocument | null = null;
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
  rows = 0;
  spellcheck = true;
  id = '';
  focused = 0;

  constructor(readonly tagName: string) {}

  get firstChild(): FakeNode | null { return this.children[0] ?? null; }
  readonly classList = {
    _tokens: (): string[] => this.className.split(/\s+/).filter((t) => t.length > 0),
    contains: (name: string): boolean => this.classList._tokens().includes(name),
    add: (name: string): void => {
      if (!this.classList.contains(name)) this.className = [...this.classList._tokens(), name].join(' ');
    },
    remove: (name: string): void => {
      this.className = this.classList._tokens().filter((t) => t !== name).join(' ');
    },
    toggle: (name: string, force?: boolean): boolean => {
      const want = force === undefined ? !this.classList.contains(name) : force;
      if (want) this.classList.add(name); else this.classList.remove(name);
      return want;
    },
  };

  setAttribute(name: string, value: string): void {
    this.attributes.set(name, String(value));
    if (name === 'id') this.id = String(value);
  }
  getAttribute(name: string): string | undefined { return this.attributes.get(name); }
  appendChild(child: FakeNode): FakeNode {
    child.parent = this;
    this.children.push(child);
    return child;
  }
  append(...nodes: FakeNode[]): void { for (const node of nodes) this.appendChild(node); }
  removeChild(child: FakeNode): FakeNode {
    const index = this.children.indexOf(child);
    if (index >= 0) this.children.splice(index, 1);
    child.parent = null;
    return child;
  }
  remove(): void { this.parent?.removeChild(this); }
  addEventListener(kind: string, listener: (event: FakeEvent) => void): void {
    this.listeners.set(kind, [...(this.listeners.get(kind) ?? []), listener]);
  }
  removeEventListener(kind: string, listener: (event: FakeEvent) => void): void {
    this.listeners.set(kind, (this.listeners.get(kind) ?? []).filter((entry) => entry !== listener));
  }
  focus(): void {
    this.focused++;
    if (this.ownerDocument) this.ownerDocument.activeElement = this;
  }
  scrollIntoView(): void {}
  matches(selector: string): boolean {
    if (selector.startsWith('.')) return this.classList.contains(selector.slice(1));
    return this.tagName === selector.toUpperCase();
  }
  querySelector(selector: string): FakeNode | null {
    for (const child of this.children) {
      if (child.matches(selector)) return child;
      const nested = child.querySelector(selector);
      if (nested) return nested;
    }
    return null;
  }
  descendants(predicate: (node: FakeNode) => boolean): FakeNode[] {
    const out: FakeNode[] = [];
    for (const child of this.children) {
      if (predicate(child)) out.push(child);
      out.push(...child.descendants(predicate));
    }
    return out;
  }
  fullText(): string {
    return this.textContent + this.children.map((child) => child.fullText()).join('');
  }
}

interface FakeEvent {
  key?: string;
  defaultPrevented?: boolean;
  propagationStopped?: boolean;
  preventDefault(): void;
  stopPropagation(): void;
}

class FakeDocument {
  activeElement: FakeNode | null = null;
  createElement(tag: string): FakeNode {
    const node = new FakeNode(tag.toUpperCase());
    node.ownerDocument = this;
    return node;
  }
}

const originalDocument = (globalThis as { document?: unknown }).document;
const originalWindow = (globalThis as { window?: unknown }).window;

function installDom(): FakeDocument {
  const document = new FakeDocument();
  (globalThis as { document?: unknown }).document = document;
  return document;
}

beforeEach(() => { installDom(); });
afterEach(() => {
  if (originalDocument === undefined) delete (globalThis as { document?: unknown }).document;
  else (globalThis as { document?: unknown }).document = originalDocument;
  if (originalWindow === undefined) delete (globalThis as { window?: unknown }).window;
  else (globalThis as { window?: unknown }).window = originalWindow;
});

function fire(node: FakeNode, kind: string, extra: Partial<FakeEvent> = {}): FakeEvent {
  const event: FakeEvent = {
    ...extra,
    preventDefault() { event.defaultPrevented = true; },
    stopPropagation() { event.propagationStopped = true; },
  };
  for (const listener of [...(node.listeners.get(kind) ?? [])]) listener(event);
  return event;
}

function click(node: FakeNode): void { fire(node, 'click'); }

function typeInto(node: FakeNode, value: string): void {
  node.value = value;
  fire(node, 'input');
}

function byTitle(root: FakeNode, title: string): FakeNode {
  const found = root.descendants((node) => node.tagName === 'BUTTON' && node.title === title)[0];
  if (!found) throw new Error(`Missing button titled "${title}"`);
  return found;
}

function settingsEditor(root: FakeNode, pluginId: string): FakeNode {
  const found = root.descendants((node) => node.classList.contains('ochart-indicator-settings') && node.dataset['pluginId'] === pluginId)[0];
  if (!found) throw new Error(`Missing settings editor for ${pluginId}`);
  return found;
}

function optionRow(root: FakeNode, pluginId: string): FakeNode {
  const found = root.descendants((node) => node.getAttribute('role') === 'option' && node.dataset['pluginId'] === pluginId)[0];
  if (!found) throw new Error(`Missing picker option ${pluginId}`);
  return found;
}

function memoryBridge(initial: Record<string, string> = {}): IndicatorPrefsBridge & { readonly files: Map<string, string> } {
  const files = new Map<string, string>(Object.entries(initial));
  return {
    files,
    async readWorkspaceFile(path) {
      const value = files.get(path);
      if (value === undefined) throw new Error(`ENOENT: ${path}`);
      return value;
    },
    async writeWorkspaceFile(path, content) { files.set(path, content); },
  };
}

const customScript: IndicatorPlugin = {
  id: 'script-javascript-abc12345',
  name: 'Custom Oscillator',
  pane: 'pane',
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 5, min: 1, max: 100 }],
  styles: [{ key: 'line', label: 'Line color', default: '#2dd4bf' }],
};

function setup(overrides: Partial<IndicatorManagerOptions> = {}) {
  const plugins = [
    ...builtinPlugins().map((p) => ({ id: p.id, name: p.name, pane: p.pane })),
    { id: customScript.id, name: customScript.name, pane: customScript.pane },
  ];
  const meta = new Map<string, IndicatorPlugin>(builtinPlugins().map((p) => [p.id, p]));
  meta.set(customScript.id, customScript);
  const studies: StudyInstance[] = [];
  const calls = {
    added: [] as { pluginId: string; inputs: Record<string, number | boolean | string>; styles: Record<string, string> }[],
    toggled: [] as string[],
    removed: [] as string[],
    edited: [] as string[],
    registered: [] as { source: string; language: string; name: string }[],
    scriptSourceEdited: [] as string[],
    recompiled: [] as string[],
    deleted: [] as string[],
  };
  let addResult: string | null = null;
  let registerResult: string | null = null;
  const host: { open(title: string, body: FakeNode, wide?: boolean): { element: FakeNode; close(): void }; opened: { title: string; body: FakeNode; wide: boolean; closes: number }[] } = {
    opened: [],
    open(title, body, wide = false) {
      const state = { title, body, wide, closes: 0 };
      host.opened.push(state);
      return { element: body, close: () => { state.closes++; } };
    },
  };
  const bridge = memoryBridge();
  const store = new IndicatorPreferencesStore(bridge);
  const options: IndicatorManagerOptions = {
    plugins,
    activeStudies: studies,
    getActiveStudies: () => studies,
    getPlugin: (id) => meta.get(id),
    preferences: store,
    onAddStudy: async (pluginId, inputs, styles) => {
      calls.added.push({ pluginId, inputs, styles });
      return addResult;
    },
    onToggleStudy: (id) => calls.toggled.push(id),
    onRemoveStudy: (id) => calls.removed.push(id),
    onEditStudy: (id) => calls.edited.push(id),
    onEditScriptSource: (study) => calls.scriptSourceEdited.push(study.id),
    onDeleteScript: (study) => { calls.deleted.push(study.id); return Promise.resolve(); },
    onRecompileScript: (study) => calls.recompiled.push(study.id),
    onRegisterScript: async (source, language, name) => {
      calls.registered.push({ source, language, name });
      return registerResult;
    },
    ...overrides,
  };
  return {
    host, store, bridge, calls, studies,
    setAddResult: (value: string | null) => { addResult = value; },
    setRegisterResult: (value: string | null) => { registerResult = value; },
    open() {
      const handle = openIndicatorManagerDialog(host as never, options);
      return { handle, state: host.opened[host.opened.length - 1]! };
    },
  };
}

const flush = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

/* ---------------------------------- tests ---------------------------------- */

describe('indicator manager picker dialog', () => {
  it('renders a searchable categorized picker with overlay/pane badges and accessible roles', async () => {
    const ctx = setup();
    const { state } = ctx.open();
    await flush();
    expect(state.title).toBe('Indicators & scripts');
    expect(state.wide).toBe(true);
    const body = state.body;
    const search = body.descendants((n) => n.getAttribute('aria-label') === 'Filter indicators')[0] as FakeNode;
    expect(search.getAttribute('role')).toBe('searchbox');
    expect(search.type).toBe('search');
    const list = body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    expect(list).toBeDefined();
    expect(search.getAttribute('aria-controls')).toBe(list.id);
    expect(body.descendants((n) => n.getAttribute('role') === 'tab').length).toBe(0);
    for (const title of ['Moving Averages', 'Volatility', 'Momentum', 'Trend', 'Volume', 'Custom / Scripts']) {
      expect(list.descendants((n) => n.dataset['category'] === title).length, title).toBeGreaterThan(0);
    }
    const headings = list.children.filter((n) => n.dataset['category'] !== undefined).map((n) => n.dataset['category']);
    expect(headings.indexOf('Moving Averages')).toBeLessThan(headings.indexOf('Volatility'));
    expect(headings.indexOf('Volume')).toBeLessThan(headings.indexOf('Custom / Scripts'));
    const options = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(options.length).toBe(pluginsCount());
    const keltner = optionRow(list, 'keltner');
    const select = keltner.children[0] as FakeNode;
    expect(select.tagName).toBe('BUTTON');
    expect(select.title).toBe('keltner');
    expect(select.fullText()).toContain('Keltner Channels');
    expect(select.fullText()).toContain('Overlay');
    const rsi = optionRow(list, 'rsi');
    expect((rsi.children[0] as FakeNode).fullText()).toContain('Pane');
    const star = keltner.children[1] as FakeNode;
    expect(star.getAttribute('aria-pressed')).toBe('false');
    expect(star.title).toBe('Add Keltner Channels to favorites');
    expect(star.fullText()).toBe('☆');
    // First option is active by default and activedescendant points at it.
    expect(options[0]?.getAttribute('aria-selected')).toBe('true');
    expect(search.getAttribute('aria-activedescendant')).toBe(options[0]?.id);
    expect(state.closes).toBe(0);
  });

  it('filters by tokens, shows empty state, and moves the active option with arrow/home/end keys', async () => {
    const ctx = setup();
    const { state } = ctx.open();
    await flush();
    const body = state.body;
    const search = body.descendants((n) => n.getAttribute('aria-label') === 'Filter indicators')[0] as FakeNode;
    const list = body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;

    typeInto(search, 'kel');
    let rows = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(rows.map((n) => n.dataset['pluginId'])).toEqual(['keltner']);
    expect(list.descendants((n) => n.dataset['category'] === 'Volatility').length).toBe(1);
    expect(search.getAttribute('aria-activedescendant')).toBe(rows[0]?.id);

    typeInto(search, 'zzz-nothing');
    rows = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(rows.length).toBe(0);
    expect(list.fullText()).toContain('No indicators match "zzz-nothing"');
    expect(search.getAttribute('aria-activedescendant')).toBe('');

    typeInto(search, '');
    rows = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(rows.length).toBe(pluginsCount());
    expect(rows[0]?.getAttribute('aria-selected')).toBe('true');
    fire(search, 'keydown', { key: 'ArrowDown' });
    expect(rows[1]?.getAttribute('aria-selected')).toBe('true');
    expect(search.getAttribute('aria-activedescendant')).toBe(rows[1]?.id);
    fire(search, 'keydown', { key: 'End' });
    expect(rows[rows.length - 1]?.getAttribute('aria-selected')).toBe('true');
    fire(search, 'keydown', { key: 'ArrowDown' });
    expect(rows[0]?.getAttribute('aria-selected')).toBe('true');
    fire(search, 'keydown', { key: 'ArrowUp' });
    expect(rows[rows.length - 1]?.getAttribute('aria-selected')).toBe('true');
    fire(search, 'keydown', { key: 'Home' });
    expect(rows[0]?.getAttribute('aria-selected')).toBe('true');

    // Enter selects the active option and reveals its descriptor-driven editor.
    typeInto(search, 'adx');
    const adxRows = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(adxRows.map((n) => n.dataset['pluginId'])).toEqual(['adx']);
    fire(search, 'keydown', { key: 'Enter' });
    const editor = settingsEditor(body, 'adx');
    expect(editor.fullText()).toContain('ADX / DMI');
    const input = editor.descendants((n) => n.dataset['fieldKey'] === 'diLength')[0]?.children[1] as FakeNode;
    expect(input.value).toBe('14');

    // Escape closes the dialog.
    const escape = fire(search, 'keydown', { key: 'Escape' });
    expect(escape.propagationStopped).toBe(true);
    expect(state.closes).toBe(1);
  });

  it('adds the selected indicator with edited inputs/styles, surfaces errors and records recents', async () => {
    const ctx = setup();
    const { state } = ctx.open();
    await flush();
    const body = state.body;
    const search = body.descendants((n) => n.getAttribute('aria-label') === 'Filter indicators')[0] as FakeNode;
    typeInto(search, 'weighted');
    const pickerList = body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    const wmaRow = optionRow(pickerList, 'wma');
    expect(wmaRow.children[0]?.fullText()).toContain('Weighted Moving Average');
    click(wmaRow.children[0] as FakeNode);
    const editor = settingsEditor(body, 'wma');
    const field = (key: string): FakeNode =>
      editor.descendants((n) => n.dataset['fieldKey'] === key)[0]?.children[1] as FakeNode;
    typeInto(field('period'), '0');
    click(byTitle(editor, 'Add selected indicator to the active chart'));
    expect(ctx.calls.added.length).toBe(0);
    expect(editor.descendants((n) => n.className === 'ochart-form-error')[0]?.textContent).toContain('>= 1');

    typeInto(field('period'), '9');
    typeInto(field('style.line'), '#123456');
    typeInto(field('style.lineWidth'), '4');
    ctx.setAddResult('compute failed: boom');
    click(byTitle(editor, 'Add selected indicator to the active chart'));
    await flush();
    expect(ctx.calls.added.length).toBe(1);
    expect(ctx.calls.added[0]?.pluginId).toBe('wma');
    expect(ctx.calls.added[0]?.inputs).toMatchObject({ period: 9, 'style.line': '#123456', 'style.lineWidth': '4' });
    expect(ctx.calls.added[0]?.styles).toEqual({ line: '#123456', lineWidth: '4' });
    expect(state.closes).toBe(0);
    expect(body.descendants((n) => n.className === 'ochart-form-error').some((n) => n.textContent === 'compute failed: boom')).toBe(true);

    ctx.setAddResult(null);
    click(byTitle(editor, 'Add selected indicator to the active chart'));
    await flush();
    expect(state.closes).toBe(1);
    await ctx.store.flush();
    expect(ctx.store.snapshot().recent[0]).toBe('wma');

    // Reopening (or restarting) ranks the recently added study first.
    const reopened = ctx.open();
    await flush();
    const list = reopened.state.body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    const headings = list.children.filter((n) => n.dataset['category'] !== undefined).map((n) => n.dataset['category']);
    expect(headings[0]).toBe('Recent');
    const firstOption = list.descendants((n) => n.getAttribute('role') === 'option')[0] as FakeNode;
    expect(firstOption.dataset['pluginId']).toBe('wma');
  });

  it('toggles favorites, persists indicator-prefs.json, survives restart and handles corrupt files', async () => {
    const ctx = setup();
    const first = ctx.open();
    await flush();
    const list = first.state.body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    const starOf = (id: string): FakeNode => optionRow(list, id).children[1] as FakeNode;
    click(starOf('sma'));
    await flush();
    expect(starOf('sma').getAttribute('aria-pressed')).toBe('true');
    expect(starOf('sma').fullText()).toBe('★');
    expect(starOf('sma').title).toBe('Remove Simple Moving Average from favorites');
    const headings = list.children.filter((n) => n.dataset['category'] !== undefined).map((n) => n.dataset['category']);
    expect(headings[0]).toBe('Favorites');
    expect(list.children[1]?.dataset['pluginId']).toBe('sma');
    // Star actions keep focus on the toggled star.
    expect(list.ownerDocument?.activeElement).toBe(starOf('sma') ?? null);
    await ctx.store.flush();
    expect(ctx.bridge.files.has(INDICATOR_PREFS_FILE)).toBe(true);
    expect(JSON.parse(ctx.bridge.files.get(INDICATOR_PREFS_FILE) ?? '{}')).toMatchObject({ favorites: ['sma'] });

    // Simulated restart with a fresh store reading the persisted workspace file.
    const restarted = new IndicatorPreferencesStore(ctx.bridge);
    const second = setup({ preferences: restarted });
    const reopened = second.open();
    await flush();
    const list2 = reopened.state.body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    expect(list2.children[0]?.dataset['category']).toBe('Favorites');
    expect(list2.children[1]?.dataset['pluginId']).toBe('sma');
    const star2 = optionRow(list2, 'sma').children[1] as FakeNode;
    expect(star2.getAttribute('aria-pressed')).toBe('true');
    click(star2);
    await flush();
    expect(list2.children[0]?.dataset['category']).not.toBe('Favorites');
    await restarted.flush();
    expect(JSON.parse(ctx.bridge.files.get(INDICATOR_PREFS_FILE) ?? '{}')['favorites']).toEqual([]);

    // Corrupt preferences file: defaults are used and the picker still renders.
    ctx.bridge.files.set(INDICATOR_PREFS_FILE, '{corrupt json');
    const corruptStore = new IndicatorPreferencesStore(ctx.bridge);
    const third = setup({ preferences: corruptStore });
    const opened = third.open();
    await flush();
    const list3 = opened.state.body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    expect(list3.descendants((n) => n.getAttribute('role') === 'option').length).toBe(pluginsCount());
    expect(list3.children[0]?.dataset['category']).toBe('Moving Averages');
  });

  it('switches to the Active tab with toggle/edit/remove and script actions', async () => {
    const ctx = setup();
    const studies: StudyInstance[] = [
      { id: 's1', pluginId: 'sma', pane: 'overlay', inputs: { period: 20 }, styles: { line: '#f0b90b' }, visible: true },
      { id: 's2', pluginId: 'pine-abc12345', pane: 'overlay', inputs: {}, styles: {}, visible: true },
      { id: 's3', pluginId: customScript.id, pane: 1, inputs: { period: 5 }, styles: { line: '#2dd4bf' }, visible: true },
    ];
    ctx.studies.push(...studies);
    const { state } = ctx.open();
    await flush();
    const body = state.body;
    click(byTitle(body, 'Active'));
    const activePanel = body.descendants((n) => n.classList.contains('ochart-tab-panel') && !n.hidden)[0] as FakeNode;
    const rows = activePanel.descendants((n) => n.className === 'ochart-object-row');
    expect(rows.length).toBe(3);
    expect(rows[0]?.fullText()).toContain('sma');
    expect(rows[0]?.fullText()).toContain('Simple Moving Average');
    expect(byTitle(rows[0] as FakeNode, 'Hide study')).toBeDefined();
    expect(byTitle(rows[0] as FakeNode, 'Edit indicator settings')).toBeDefined();
    expect(byTitle(rows[0] as FakeNode, 'Remove study')).toBeDefined();
    expect(rows[0]?.descendants((n) => n.title === 'Edit source code').length).toBe(0);

    click(byTitle(rows[0] as FakeNode, 'Hide study'));
    expect(ctx.calls.toggled).toEqual(['s1']);
    click(byTitle(rows[0] as FakeNode, 'Edit indicator settings'));
    expect(ctx.calls.edited).toEqual(['s1']);
    click(byTitle(rows[0] as FakeNode, 'Remove study'));
    expect(ctx.calls.removed).toEqual(['s1']);

    const scriptRow = rows[1] as FakeNode;
    click(byTitle(scriptRow, 'Edit source code'));
    expect(ctx.calls.scriptSourceEdited).toEqual(['s2']);
    click(byTitle(scriptRow, 'Recompile script'));
    expect(ctx.calls.recompiled).toEqual(['s2']);
    click(byTitle(scriptRow, 'Delete script'));
    await flush();
    expect(ctx.calls.deleted).toEqual(['s2']);

    // Returning to Indicators shows the picker again.
    click(byTitle(body, 'Indicators'));
    const list = body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    expect(list.descendants((n) => n.getAttribute('role') === 'option').length).toBe(pluginsCount());
  });

  it('shows a script editor that validates input, compiles scripts and reports errors', async () => {
    const ctx = setup();
    const { state } = ctx.open();
    await flush();
    const body = state.body;
    click(byTitle(body, 'Script editor'));
    const name = body.descendants((n) => n.getAttribute('aria-label') === 'Script name')[0] as FakeNode;
    const language = body.descendants((n) => n.getAttribute('aria-label') === 'Language')[0] as FakeNode;
    const source = body.descendants((n) => n.getAttribute('aria-label') === 'Script source')[0] as FakeNode;
    const compile = byTitle(body, 'Compile script and add to the chart');
    expect(language.descendants((n) => n.tagName === 'OPTION').map((n) => n.value)).toEqual(['javascript', 'typescript', 'pine', 'python']);

    click(compile);
    expect(ctx.calls.registered.length).toBe(0);
    const error = body.descendants((n) => n.className === 'ochart-form-error')[0] as FakeNode;
    expect(error.textContent).toBe('Enter script source first.');
    expect(error.getAttribute('role')).toBe('alert');

    typeInto(name, 'My Pine');
    language.value = 'pine';
    typeInto(source, '//@version=5\nindicator("My Pine")\nplot(close)');
    ctx.setRegisterResult('line 1: unsupported');
    click(compile);
    await flush();
    expect(ctx.calls.registered).toEqual([{ source: '//@version=5\nindicator("My Pine")\nplot(close)', language: 'pine', name: 'My Pine' }]);
    expect(error.textContent).toBe('line 1: unsupported');
    expect(state.closes).toBe(0);

    ctx.setRegisterResult(null);
    click(compile);
    await flush();
    expect(state.closes).toBe(1);

    // Default name when blank.
    const second = setup();
    const opened = second.open();
    await flush();
    click(byTitle(opened.state.body, 'Script editor'));
    typeInto(opened.state.body.descendants((n) => n.getAttribute('aria-label') === 'Script source')[0] as FakeNode, 'plot(close)');
    click(byTitle(opened.state.body, 'Compile script and add to the chart'));
    await flush();
    expect(second.calls.registered[0]?.name).toBe('Untitled script');
    expect(second.calls.registered[0]?.language).toBe('javascript');
  });

  it('exposes pane metadata for custom script plugins in the settings editor', async () => {
    const ctx = setup();
    const { state } = ctx.open();
    await flush();
    const body = state.body;
    const search = body.descendants((n) => n.getAttribute('aria-label') === 'Filter indicators')[0] as FakeNode;
    typeInto(search, 'custom oscillator');
    const list = body.descendants((n) => n.getAttribute('role') === 'listbox')[0] as FakeNode;
    const rows = list.descendants((n) => n.getAttribute('role') === 'option');
    expect(rows.map((n) => n.dataset['pluginId'])).toEqual([customScript.id]);
    expect(list.children[0]?.dataset['category']).toBe('Custom / Scripts');
    fire(search, 'keydown', { key: 'Enter' });
    const editor = settingsEditor(body, customScript.id);
    expect(editor.fullText()).toContain('Custom Oscillator');
    expect(editor.fullText()).toContain('Oscillator pane');
  });
});

function pluginsCount(): number {
  return builtinPlugins().length + 1;
}
