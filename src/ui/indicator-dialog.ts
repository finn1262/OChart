import type {
  IndicatorInputDef, IndicatorInputs, IndicatorPlugin, IndicatorStyles,
} from '../shared/types.js';
import {
  isValidColor, resolveIndicatorConfiguration, STYLE_INPUT_PREFIX, styleInputsFromStyles,
  validateIndicatorInputs,
} from '../indicators/settings.js';
import { el, makeButton } from './dom.js';

/** Minimal DialogLayer shape so the editor can be mounted by the shell or dialogs module. */
export interface IndicatorDialogHost {
  open(title: string, body: HTMLElement, wide?: boolean): { close(): void };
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
    if (isValidColor(candidate)) bareStyles[def.key] = candidate.trim();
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
