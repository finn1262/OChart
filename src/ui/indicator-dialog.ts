import type {
  IndicatorInputDef, IndicatorInputs, IndicatorPlugin, IndicatorStyles, ScriptLanguage, StudyInstance,
} from '../shared/types.js';
import {
  isValidColor, MAX_LINE_WIDTH, MIN_LINE_WIDTH, parseLineWidth, resolveIndicatorConfiguration,
  STYLE_INPUT_PREFIX, styleInputsFromStyles, validateIndicatorInputs,
} from '../indicators/settings.js';
import {
  buildPickerGroups, IndicatorPreferencesStore, isScriptPluginId,
  type IndicatorPickerGroup, type IndicatorPickerPlugin,
} from '../indicators/picker.js';
import { clearChildren, el, makeButton } from './dom.js';

/** Minimal DialogLayer shape so editors/dialogs can be mounted by the shell or dialogs module. */
export interface IndicatorDialogHost {
  open(title: string, body: HTMLElement, wide?: boolean): { readonly element?: HTMLElement; close(): void };
}

export interface IndicatorManagerOptions {
  readonly plugins: readonly { id: string; name: string; pane: 'overlay' | 'pane' }[];
  readonly activeStudies: readonly StudyInstance[];
  /** Optional live study list used by the Active tab after mutations. */
  readonly getActiveStudies?: () => readonly StudyInstance[];
  readonly onAddStudy: (
    pluginId: string,
    inputs: Record<string, number | boolean | string>,
    styles: Record<string, string>,
  ) => Promise<string | null>;
  readonly onToggleStudy: (studyId: string) => void;
  readonly onRemoveStudy: (studyId: string) => void;
  readonly onRegisterScript: (source: string, language: ScriptLanguage, name: string) => Promise<string | null>;
  /** Resolves declared inputs and styles for descriptor-driven editing. */
  readonly getPlugin?: (id: string) => IndicatorPlugin | undefined;
  readonly onEditStudy?: (studyId: string) => void;
  readonly onEditScriptSource?: (study: StudyInstance) => void;
  readonly onDeleteScript?: (study: StudyInstance) => void;
  readonly onRecompileScript?: (study: StudyInstance) => void;
  /** Optional shared favorites/recents store; defaults to workspace-backed indicator-prefs.json. */
  readonly preferences?: IndicatorPreferencesStore;
}

export interface IndicatorSettingsEditorOptions {
  readonly plugin: IndicatorPlugin;
  /** Current study inputs/styles, including `style.<key>` or bare style keys. */
  readonly initialInputs?: IndicatorInputs | IndicatorStyles;
  readonly onSave: (inputs: IndicatorInputs, styles: IndicatorStyles) => void;
  readonly onCancel?: () => void;
  readonly onReset?: () => void;
  readonly showActions?: boolean;
  readonly submitLabel?: string;
}

export interface IndicatorSettingsEditor {
  readonly element: HTMLElement;
  /** Reads the current control values as a full IndicatorInputs payload (including style.* keys). */
  readInputs(): IndicatorInputs;
  readStyles(): IndicatorStyles;
  reset(): void;
  /** Returns the first validation error, or undefined when every control value is valid. */
  validate(): string | undefined;
  destroy(): void;
}

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

function colorPickerValue(color: string): string {
  if (HEX_COLOR.test(color)) return color;
  const short = /^#([0-9a-fA-F]{3})$/.exec(color);
  if (short?.[1]) {
    const [r, g, b] = short[1].split('');
    return `#${r}${r}${g}${g}${b}${b}`;
  }
  return '#4f9cff';
}

function labelFor(key: string): HTMLElement {
  const wrapper = el('label', 'ochart-field');
  wrapper.dataset.fieldKey = key;
  return wrapper;
}

/**
 * Descriptor-driven editor for all declared inputs and styles of an IndicatorPlugin.
 * Emits validated IndicatorInputs (declared inputs + style.* overrides) on save.
 */
export function createIndicatorSettingsEditor(
  options: IndicatorSettingsEditorOptions,
): IndicatorSettingsEditor {
  const { plugin } = options;
  const root = el('div', 'ochart-study-form ochart-indicator-settings');
  root.dataset.pluginId = plugin.id;

  const header = el('div', 'ochart-panel-header');
  header.appendChild(el('span', 'ochart-panel-title', plugin.name));
  header.appendChild(el('span', 'ochart-muted', plugin.pane === 'pane' ? 'Oscillator pane' : 'Overlay'));
  root.appendChild(header);
  if (plugin.description) root.appendChild(el('div', 'ochart-muted', plugin.description));

  const initial = options.initialInputs ?? {};
  const defaults: IndicatorInputs = {
    ...Object.fromEntries(plugin.inputs.map((input) => [input.key, input.default])),
    ...Object.fromEntries(plugin.styles.map((style) => [STYLE_INPUT_PREFIX + style.key, style.default])),
  };
  const bareStyles: IndicatorStyles = {};
  for (const def of plugin.styles) {
    const candidate = initial[def.key] ?? initial[STYLE_INPUT_PREFIX + def.key];
    if (def.kind === 'width') {
      const width = parseLineWidth(candidate);
      if (width !== undefined) bareStyles[def.key] = String(width);
    } else if (isValidColor(candidate)) {
      bareStyles[def.key] = candidate.trim();
    }
  }
  const starting: IndicatorInputs = {
    ...defaults,
    ...Object.fromEntries(
      Object.entries(initial).filter(([key]) => plugin.inputs.some((input) => input.key === key)),
    ),
    ...styleInputsFromStyles(bareStyles),
  };

  const inputControls = new Map<string, HTMLInputElement>();
  const styleControls = new Map<string, HTMLInputElement>();
  const stylePickers = new Map<string, HTMLInputElement>();

  if (plugin.inputs.length > 0) {
    root.appendChild(el('div', 'ochart-panel-title', 'Inputs'));
    for (const def of plugin.inputs) {
      const row = labelFor(def.key);
      row.appendChild(el('span', 'ochart-field-label', def.label));
      const control = controlForInput(def, starting[def.key]);
      control.setAttribute('aria-label', def.label);
      inputControls.set(def.key, control);
      row.appendChild(control);
      root.appendChild(row);
    }
  }

  if (plugin.styles.length > 0) {
    root.appendChild(el('div', 'ochart-panel-title', 'Styles'));
    for (const def of plugin.styles) {
      const row = labelFor(STYLE_INPUT_PREFIX + def.key);
      row.appendChild(el('span', 'ochart-field-label', def.label));
      if (def.kind === 'width') {
        const width = el('input', 'ochart-input');
        width.type = 'number';
        width.min = String(MIN_LINE_WIDTH);
        width.max = String(MAX_LINE_WIDTH);
        width.step = '1';
        width.value = String(parseLineWidth(starting[STYLE_INPUT_PREFIX + def.key]) ?? parseLineWidth(def.default) ?? 2);
        width.setAttribute('aria-label', def.label);
        styleControls.set(def.key, width);
        row.appendChild(width);
        root.appendChild(row);
        continue;
      }
      const text = el('input', 'ochart-input');
      text.type = 'text';
      text.value = String(starting[STYLE_INPUT_PREFIX + def.key] ?? def.default);
      text.placeholder = def.default;
      text.setAttribute('aria-label', def.label);
      const picker = el('input');
      picker.type = 'color';
      picker.value = colorPickerValue(text.value);
      picker.setAttribute('aria-label', `${def.label} picker`);
      picker.addEventListener('input', () => { text.value = picker.value; });
      text.addEventListener('input', () => { picker.value = colorPickerValue(text.value); });
      styleControls.set(def.key, text);
      stylePickers.set(def.key, picker);
      row.append(picker, text);
      root.appendChild(row);
    }
  }

  const error = el('div', 'ochart-form-error');
  error.setAttribute('role', 'alert');
  root.appendChild(error);

  function readInputs(): IndicatorInputs {
    const raw: IndicatorInputs = {};
    for (const def of plugin.inputs) {
      const control = inputControls.get(def.key);
      if (!control) continue;
      raw[def.key] = def.type === 'boolean' ? control.checked : control.value;
    }
    for (const def of plugin.styles) {
      const control = styleControls.get(def.key);
      if (control) raw[STYLE_INPUT_PREFIX + def.key] = control.value.trim();
    }
    return resolveIndicatorConfiguration(plugin, raw).computeInputs;
  }

  function readStyles(): IndicatorStyles {
    const raw: IndicatorInputs = {};
    for (const def of plugin.styles) {
      raw[STYLE_INPUT_PREFIX + def.key] = styleControls.get(def.key)?.value.trim() ?? def.default;
    }
    return resolveIndicatorConfiguration(plugin, raw).styles;
  }

  function candidateValues(): IndicatorInputs {
    const raw: IndicatorInputs = {};
    for (const def of plugin.inputs) {
      const control = inputControls.get(def.key);
      if (!control) continue;
      raw[def.key] = def.type === 'boolean' ? control.checked : control.value;
    }
    for (const def of plugin.styles) {
      raw[STYLE_INPUT_PREFIX + def.key] = styleControls.get(def.key)?.value.trim() ?? def.default;
    }
    return raw;
  }

  function validate(): string | undefined {
    return validateIndicatorInputs(plugin, candidateValues());
  }

  function reset(): void {
    error.textContent = '';
    for (const def of plugin.inputs) {
      const control = inputControls.get(def.key);
      if (!control) continue;
      if (def.type === 'boolean') control.checked = Boolean(def.default);
      else control.value = String(def.default);
    }
    for (const def of plugin.styles) {
      const text = styleControls.get(def.key);
      const picker = stylePickers.get(def.key);
      if (text) text.value = def.default;
      if (picker) picker.value = colorPickerValue(def.default);
    }
    options.onReset?.();
  }

  if (options.showActions !== false) {
    const footer = el('div', 'ochart-dialog-footer');
    footer.append(
      makeButton({ label: 'Cancel', title: 'Cancel indicator settings', onClick: () => { error.textContent = ''; options.onCancel?.(); } }),
      makeButton({ label: 'Reset', title: 'Reset to defaults', onClick: reset }),
      makeButton({
        className: 'ochart-btn ochart-btn-primary',
        label: options.submitLabel ?? 'Save indicator',
        title: 'Save indicator settings',
        onClick: () => {
          const problem = validate();
          if (problem) {
            error.textContent = problem;
            return;
          }
          error.textContent = '';
          options.onSave(readInputs(), readStyles());
        },
      }),
    );
    root.appendChild(footer);
  }

  return {
    element: root,
    readInputs,
    readStyles,
    reset,
    validate,
    destroy() { error.textContent = ''; },
  };
}

function controlForInput(def: IndicatorInputDef, value: number | boolean | string | undefined): HTMLInputElement {
  if (def.type === 'boolean') {
    const box = el('input');
    box.type = 'checkbox';
    box.checked = typeof value === 'boolean' ? value : Boolean(def.default);
    return box;
  }
  const input = el('input', 'ochart-input');
  if (def.type === 'number' || def.type === 'integer') {
    input.type = 'number';
    input.step = def.type === 'integer' ? '1' : 'any';
    if (def.min !== undefined) input.min = String(def.min);
    if (def.max !== undefined) input.max = String(def.max);
  } else {
    input.type = 'text';
    if (def.type === 'color') input.placeholder = '#4f9cff';
  }
  input.value = value === undefined ? String(def.default) : String(value);
  return input;
}

/** Opens the descriptor-driven editor inside a DialogLayer-compatible host. */
export function openIndicatorSettingsDialog(
  host: IndicatorDialogHost,
  plugin: IndicatorPlugin,
  initialInputs: IndicatorInputs | IndicatorStyles | undefined,
  onSave: (inputs: IndicatorInputs, styles: IndicatorStyles) => void,
  options?: { readonly onCancel?: () => void; readonly onReset?: () => void },
): { readonly element: HTMLElement; readonly editor: IndicatorSettingsEditor; close(): void } {
  const editor = createIndicatorSettingsEditor({
    plugin,
    ...(initialInputs === undefined ? {} : { initialInputs }),
    onSave: (inputs, styles) => {
      onSave(inputs, styles);
      handle.close();
    },
    onCancel: () => {
      options?.onCancel?.();
      handle.close();
    },
    ...(options?.onReset === undefined ? {} : { onReset: options.onReset }),
  });
  const handle = host.open(`${plugin.name} settings`, editor.element);
  return { element: editor.element, editor, close: () => handle.close() };
}

interface PickerRow {
  readonly plugin: IndicatorPickerPlugin;
  readonly row: HTMLElement;
  readonly select: HTMLButtonElement;
  readonly star: HTMLButtonElement;
}

function eventKey(event: Event): string {
  return (event as KeyboardEvent).key ?? '';
}

/**
 * Full indicator manager dialog body: categorized searchable picker with favorites,
 * Active studies tab and the custom script editor. Mounted by openIndicatorDialog.
 */
export function openIndicatorManagerDialog(
  host: IndicatorDialogHost,
  options: IndicatorManagerOptions,
): { readonly element: HTMLElement; close(): void } {
  let closed = false;
  const body = el('div', 'ochart-dialog-body');
  const tabs = el('div', 'ochart-tabs');
  const panels = el('div', 'ochart-tab-panels');
  const studyPanel = el('div', 'ochart-tab-panel');
  const activePanel = el('div', 'ochart-tab-panel');
  const scriptPanel = el('div', 'ochart-tab-panel');
  panels.append(studyPanel, activePanel, scriptPanel);

  const tabButtons = new Map<string, HTMLButtonElement>();
  const activate = (name: 'studies' | 'active' | 'scripts'): void => {
    studyPanel.hidden = name !== 'studies';
    activePanel.hidden = name !== 'active';
    scriptPanel.hidden = name !== 'scripts';
    for (const [key, button] of tabButtons) {
      const active = key === name;
      button.classList.toggle('is-active', active);
      button.setAttribute('aria-pressed', String(active));
    }
    if (name === 'active') renderActive();
    if (name === 'studies') filter.focus?.();
  };
  for (const [key, label] of [['studies', 'Indicators'], ['active', 'Active'], ['scripts', 'Script editor']] as const) {
    const button = makeButton({ className: 'ochart-tab', label, title: label, onClick: () => activate(key) });
    tabButtons.set(key, button);
    tabs.appendChild(button);
  }

  // Indicators tab: search + categorized picker + descriptor-driven editor
  const filter = el('input', 'ochart-input');
  filter.type = 'search';
  filter.placeholder = 'Filter indicators…';
  filter.setAttribute('aria-label', 'Filter indicators');
  filter.setAttribute('role', 'searchbox');
  filter.setAttribute('aria-controls', 'ochart-indicator-picker-list');
  filter.setAttribute('autocomplete', 'off');
  studyPanel.appendChild(filter);
  const pluginList = el('div', 'ochart-picker-list');
  pluginList.id = 'ochart-indicator-picker-list';
  // A list (not a listbox): each row holds two real buttons (select + favorite),
  // and ARIA options must not contain focusable descendants.
  pluginList.setAttribute('role', 'list');
  pluginList.setAttribute('aria-label', 'Indicators');
  const detail = el('div', 'ochart-study-form');
  studyPanel.append(pluginList, detail);
  const studyError = el('div', 'ochart-form-error');
  studyError.setAttribute('role', 'alert');

  const store = options.preferences ?? new IndicatorPreferencesStore();
  let selectedPlugin: string | null = null;
  let activeIndex = 0;
  let rows: PickerRow[] = [];
  let groups: IndicatorPickerGroup[] = [];
  // Rows are only built after indicator-prefs.json has loaded (or failed to load),
  // so async preference reads can never swap an option out from under a click.
  let prefsReady = store.loaded;

  function pickerPlugins(): IndicatorPickerPlugin[] {
    return options.plugins.map((entry) => {
      const full = options.getPlugin?.(entry.id);
      return {
        id: entry.id,
        name: full?.name ?? entry.name,
        pane: full?.pane ?? entry.pane,
        ...(full?.category === undefined ? {} : { category: full.category }),
        ...(full?.description === undefined ? {} : { description: full.description }),
      };
    });
  }

  function applyActive(): void {
    if (rows.length === 0) {
      activeIndex = -1;
      return;
    }
    if (activeIndex < 0) activeIndex = 0;
    if (activeIndex >= rows.length) activeIndex = rows.length - 1;
    rows.forEach((entry, index) => {
      const active = index === activeIndex;
      entry.row.classList.toggle('is-active', active);
      entry.select.classList.toggle('is-active', active || entry.plugin.id === selectedPlugin);
      entry.select.setAttribute('aria-current', active ? 'true' : 'false');
    });
  }

  function scrollActiveIntoView(): void {
    const row = rows[activeIndex]?.row;
    const scroll = (row as unknown as { scrollIntoView?: (options: { block: string }) => void } | undefined)?.scrollIntoView;
    if (typeof scroll === 'function') scroll.call(row, { block: 'nearest' });
  }

  function moveActive(delta: number): void {
    if (rows.length === 0) return;
    if (activeIndex < 0) activeIndex = delta > 0 ? 0 : rows.length - 1;
    else activeIndex = (activeIndex + delta + rows.length) % rows.length;
    applyActive();
    scrollActiveIntoView();
  }

  function selectPlugin(id: string): void {
    selectedPlugin = id;
    renderPlugins();
    applyActive();
    renderDetail();
  }

  async function toggleFavorite(pluginId: string): Promise<void> {
    const activeId = activeIndex >= 0 ? rows[activeIndex]?.plugin.id : undefined;
    await store.toggleFavorite(pluginId);
    if (closed) return;
    renderPlugins();
    if (activeId !== undefined) {
      const index = rows.findIndex((candidate) => candidate.plugin.id === activeId);
      if (index >= 0) {
        activeIndex = index;
        applyActive();
      }
    }
    const entry = rows.find((candidate) => candidate.plugin.id === pluginId);
    const target = entry?.star ?? entry?.select;
    target?.focus?.();
  }

  function renderPlugins(): void {
    clearChildren(pluginList);
    rows = [];
    if (!prefsReady) {
      pluginList.appendChild(el('div', 'ochart-empty', 'Loading indicators…'));
      return;
    }
    const query = filter.value;
    groups = buildPickerGroups(pickerPlugins(), store.snapshot(), query);
    if (groups.length === 0) {
      pluginList.appendChild(el('div', 'ochart-empty', query.trim().length > 0
        ? `No indicators match "${query.trim()}"`
        : 'No indicators available'));
      applyActive();
      return;
    }
    for (const group of groups) {
      const heading = el('div', 'ochart-menu-title', group.title);
      heading.setAttribute('role', 'heading');
      heading.setAttribute('aria-level', '3');
      heading.dataset.category = group.title;
      pluginList.appendChild(heading);
      for (const plugin of group.plugins) {
        const row = el('div', 'ochart-picker-row');
        row.setAttribute('role', 'listitem');
        row.dataset.pluginId = plugin.id;
        row.dataset.pane = plugin.pane;
        row.id = `ochart-picker-row-${rows.length}`;
        const select = makeButton({
          className: 'ochart-menu-row',
          label: plugin.name,
          title: plugin.id,
          onClick: () => selectPlugin(plugin.id),
        });
        select.appendChild(el('span', 'ochart-object-flag', plugin.pane === 'pane' ? 'Pane' : 'Overlay'));
        const favorite = store.isFavorite(plugin.id);
        const star = makeButton({
          className: favorite ? 'ochart-icon-btn is-active' : 'ochart-icon-btn',
          label: favorite ? '★' : '☆',
          title: `${favorite ? 'Remove' : 'Add'} ${plugin.name} ${favorite ? 'from' : 'to'} favorites`,
          pressed: favorite,
          onClick: () => { void toggleFavorite(plugin.id); },
        });
        star.dataset.favoriteFor = plugin.id;
        row.append(select, star);
        pluginList.appendChild(row);
        rows.push({ plugin, row, select, star });
      }
    }
    applyActive();
  }

  function renderDetail(): void {
    clearChildren(detail);
    studyError.textContent = '';
    const plugin = selectedPlugin === null ? undefined : options.getPlugin?.(selectedPlugin);
    if (!plugin) {
      detail.appendChild(el('div', 'ochart-empty', 'Choose an indicator to edit its declared inputs and styles'));
      return;
    }
    const editor = createIndicatorSettingsEditor({
      plugin,
      onSave: (inputs, styles) => {
        void options.onAddStudy(plugin.id, inputs, styles).then((error) => {
          studyError.textContent = error ?? '';
          if (!error) {
            void store.recordUse(plugin.id);
            handle.close();
          }
        });
      },
    });
    // Preserve the documented Add indicator button title for existing running-app QA.
    const submit = editor.element.querySelector<HTMLButtonElement>('.ochart-btn-primary');
    if (submit) submit.title = 'Add selected indicator to the active chart';
    detail.append(editor.element, studyError);
  }

  filter.addEventListener('input', () => {
    activeIndex = 0;
    renderPlugins();
  });
  filter.addEventListener('keydown', (event) => {
    const key = eventKey(event);
    if (key === 'ArrowDown') {
      event.preventDefault();
      moveActive(1);
    } else if (key === 'ArrowUp') {
      event.preventDefault();
      moveActive(-1);
    } else if (key === 'Home') {
      event.preventDefault();
      activeIndex = 0;
      applyActive();
      scrollActiveIntoView();
    } else if (key === 'End') {
      event.preventDefault();
      activeIndex = rows.length - 1;
      applyActive();
      scrollActiveIntoView();
    } else if (key === 'Enter') {
      const active = rows[activeIndex];
      if (active) {
        event.preventDefault();
        selectPlugin(active.plugin.id);
        const first = detail.querySelector<HTMLElement>('input');
        first?.focus?.();
      }
    } else if (key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
    }
  });
  pluginList.addEventListener('keydown', (event) => {
    const key = eventKey(event);
    if (key === 'ArrowDown' || key === 'ArrowUp') {
      event.preventDefault();
      moveActive(key === 'ArrowDown' ? 1 : -1);
      rows[activeIndex]?.select.focus?.();
    } else if (key === 'Home') {
      event.preventDefault();
      activeIndex = 0;
      applyActive();
      rows[activeIndex]?.select.focus?.();
    } else if (key === 'End') {
      event.preventDefault();
      activeIndex = rows.length - 1;
      applyActive();
      rows[activeIndex]?.select.focus?.();
    } else if (key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
    }
  });

  renderPlugins();
  renderDetail();
  if (!prefsReady) {
    void store.load().then(() => {
      if (closed) return;
      prefsReady = true;
      activeIndex = 0;
      renderPlugins();
    });
  }

  // Active studies tab
  function renderActive(): void {
    clearChildren(activePanel);
    const studies = options.getActiveStudies?.() ?? options.activeStudies;
    if (studies.length === 0) {
      activePanel.appendChild(el('div', 'ochart-empty', 'No active studies on this chart'));
      return;
    }
    for (const study of studies) {
      const row = el('div', 'ochart-object-row');
      row.dataset.studyId = study.id;
      const plugin = options.getPlugin?.(study.pluginId);
      row.appendChild(el('span', 'ochart-object-name', study.pluginId));
      if (plugin && plugin.name && plugin.name !== study.pluginId) {
        row.appendChild(el('span', 'ochart-muted', plugin.name));
      }
      row.appendChild(el('span', 'ochart-object-flag', plugin?.pane === 'pane' ? 'Pane' : 'Overlay'));
      row.appendChild(makeButton({
        className: 'ochart-icon-btn',
        iconName: study.visible ? 'eye' : 'eyeOff',
        title: study.visible ? 'Hide study' : 'Show study',
        onClick: () => {
          options.onToggleStudy(study.id);
          renderActive();
        },
      }));
      if (options.onEditStudy) {
        row.appendChild(makeButton({
          className: 'ochart-icon-btn',
          iconName: 'sliders',
          title: 'Edit indicator settings',
          onClick: () => options.onEditStudy?.(study.id),
        }));
      }
      const isScript = isScriptPluginId(study.pluginId);
      if (isScript && options.onEditScriptSource) {
        row.appendChild(makeButton({
          className: 'ochart-icon-btn',
          iconName: 'script',
          title: 'Edit source code',
          onClick: () => options.onEditScriptSource?.(study),
        }));
      }
      if (isScript && options.onRecompileScript) {
        row.appendChild(makeButton({
          className: 'ochart-icon-btn',
          iconName: 'refresh',
          title: 'Recompile script',
          onClick: () => options.onRecompileScript?.(study),
        }));
      }
      if (isScript && options.onDeleteScript) {
        row.appendChild(makeButton({
          className: 'ochart-icon-btn',
          iconName: 'close',
          title: 'Delete script',
          onClick: () => { void Promise.resolve(options.onDeleteScript?.(study)).then(renderActive); },
        }));
      }
      row.appendChild(makeButton({
        className: 'ochart-icon-btn',
        iconName: 'trash',
        title: 'Remove study',
        onClick: () => {
          options.onRemoveStudy(study.id);
          renderActive();
        },
      }));
      activePanel.appendChild(row);
    }
  }
  renderActive();

  // Script editor tab
  const nameInput = el('input', 'ochart-input');
  nameInput.placeholder = 'Script name';
  nameInput.setAttribute('aria-label', 'Script name');
  const languageSelect = el('select', 'ochart-input');
  languageSelect.setAttribute('aria-label', 'Language');
  for (const language of ['javascript', 'typescript', 'pine', 'python'] as const) {
    const option = el('option', '', language);
    option.value = language;
    languageSelect.appendChild(option);
  }
  languageSelect.value = 'javascript';
  const sourceArea = el('textarea', 'ochart-code-area');
  sourceArea.rows = 12;
  sourceArea.spellcheck = false;
  sourceArea.setAttribute('aria-label', 'Script source');
  sourceArea.placeholder = '// Original O-Chart indicator script';
  const scriptError = el('div', 'ochart-form-error');
  scriptError.setAttribute('role', 'alert');
  const scriptFooter = el('div', 'ochart-dialog-footer');
  scriptFooter.appendChild(makeButton({
    className: 'ochart-btn ochart-btn-primary',
    label: 'Compile & add',
    title: 'Compile script and add to the chart',
    onClick: () => {
      const source = sourceArea.value.trim();
      if (source.length === 0) {
        scriptError.textContent = 'Enter script source first.';
        return;
      }
      void options.onRegisterScript(source, languageSelect.value as ScriptLanguage, nameInput.value.trim() || 'Untitled script')
        .then((error) => {
          scriptError.textContent = error ?? '';
          if (!error) handle.close();
        });
    },
  }));
  const field = (label: string, control: HTMLElement): HTMLElement => {
    const row = el('label', 'ochart-field');
    row.appendChild(el('span', 'ochart-field-label', label));
    row.appendChild(control);
    return row;
  };
  scriptPanel.append(
    field('Name', nameInput),
    field('Language', languageSelect),
    field('Source', sourceArea),
    scriptError,
    scriptFooter,
  );

  const closeFooter = el('div', 'ochart-dialog-footer');
  closeFooter.appendChild(makeButton({ label: 'Close', title: 'Close', onClick: () => handle.close() }));
  body.append(tabs, panels, closeFooter);

  body.addEventListener('keydown', (event) => {
    if (eventKey(event) === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      handle.close();
    }
  });

  const opened = host.open('Indicators & scripts', body, true);
  const handle = {
    element: opened.element ?? body,
    close: () => {
      if (closed) return;
      closed = true;
      opened.close();
    },
  };
  activate('studies');
  filter.focus?.();
  return handle;
}
