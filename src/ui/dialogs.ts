import type {
  DrawingAnchor, DrawingStyle, IndicatorPlugin, PriceScaleMode, ScriptLanguage, StudyInstance,
} from '../shared/types.js';
import type { ZOrderDirection } from '../chart/drawings.js';
import type { ChartAppearance } from './settings.js';
import { DEFAULT_APPEARANCE, validateAppearance } from './settings.js';
import { clearChildren, el, makeButton } from './dom.js';
import { createIndicatorSettingsEditor } from './indicator-dialog.js';

/** O-Chart modal dialogs: settings, studies/scripts and drawing properties. */

export interface DialogHandle {
  readonly element: HTMLElement;
  close(): void;
}

export class DialogLayer {
  readonly element: HTMLElement;
  private readonly handles = new Set<DialogHandle>();

  constructor(root: HTMLElement) {
    this.element = el('div', 'ochart-dialog-layer');
    root.appendChild(this.element);
  }

  get hasOpen(): boolean {
    return this.handles.size > 0;
  }

  open(title: string, body: HTMLElement, wide = false, onClose?: () => void): DialogHandle {
    this.closeAll();
    const backdrop = el('div', 'ochart-dialog-backdrop');
    const card = el('div', wide ? 'ochart-dialog is-wide' : 'ochart-dialog');
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    const header = el('div', 'ochart-dialog-header');
    header.appendChild(el('h2', 'ochart-dialog-title', title));
    header.appendChild(makeButton({
      className: 'ochart-icon-btn',
      iconName: 'close',
      title: 'Close dialog',
      onClick: () => handle.close(),
    }));
    card.append(header, body);
    backdrop.appendChild(card);
    backdrop.addEventListener('pointerdown', (event) => {
      if (event.target === backdrop) handle.close();
    });
    this.element.appendChild(backdrop);
    let closed = false;
    const handle: DialogHandle = {
      element: backdrop,
      close: () => {
        if (closed) return;
        closed = true;
        this.handles.delete(handle);
        backdrop.remove();
        onClose?.();
      },
    };
    this.handles.add(handle);
    return handle;
  }

  closeAll(): void {
    for (const handle of [...this.handles]) handle.close();
  }
}

function field(label: string, control: HTMLElement): HTMLElement {
  const row = el('label', 'ochart-field');
  row.appendChild(el('span', 'ochart-field-label', label));
  row.appendChild(control);
  return row;
}

function footer(actions: readonly HTMLElement[]): HTMLElement {
  const bar = el('div', 'ochart-dialog-footer');
  bar.append(...actions);
  return bar;
}

export function openSettingsDialog(
  layer: DialogLayer,
  appearance: ChartAppearance,
  onApply: (next: ChartAppearance) => void,
): DialogHandle {
  const body = el('div', 'ochart-dialog-body');
  const grid = el('div', 'ochart-settings-grid');
  const colors: readonly ['background' | 'panel' | 'up' | 'down' | 'grid' | 'crosshair' | 'text', string][] = [
    ['background', 'Chart background'], ['panel', 'Panel surface'], ['up', 'Rising bars'],
    ['down', 'Falling bars'], ['grid', 'Grid lines'], ['crosshair', 'Crosshair'], ['text', 'Text'],
  ];
  const colorInputs = new Map<string, HTMLInputElement>();
  for (const [key, label] of colors) {
    const input = el('input');
    input.type = 'color';
    input.value = appearance[key];
    input.setAttribute('aria-label', label);
    colorInputs.set(key, input);
    grid.appendChild(field(label, input));
  }
  body.appendChild(grid);

  const showGrid = el('input');
  showGrid.type = 'checkbox';
  showGrid.checked = appearance.showGrid;
  body.appendChild(field('Show chart grid', showGrid));

  const autoScale = el('input');
  autoScale.type = 'checkbox';
  autoScale.checked = appearance.autoScale;
  body.appendChild(field('Auto price scale', autoScale));

  const invertScale = el('input');
  invertScale.type = 'checkbox';
  invertScale.checked = appearance.invertScale;
  body.appendChild(field('Invert price scale', invertScale));

  const crosshairMode = el('select');
  for (const [value, label] of [['normal', 'Free crosshair'], ['magnet', 'Magnet to OHLC']] as const) {
    const option = el('option', '', label);
    option.value = value;
    crosshairMode.appendChild(option);
  }
  crosshairMode.value = appearance.crosshairMode;
  body.appendChild(field('Crosshair mode', crosshairMode));

  const magnetMode = el('select');
  magnetMode.setAttribute('aria-label', 'Magnet mode');
  for (const [value, label] of [['off', 'Off'], ['weak', 'Weak'], ['strong', 'Strong']] as const) {
    const option = el('option', '', label);
    option.value = value;
    magnetMode.appendChild(option);
  }
  magnetMode.value = appearance.magnetMode ?? 'off';
  body.appendChild(field('Magnet mode', magnetMode));

  const scaleMode = el('select');
  for (const [value, label] of [
    ['regular', 'Regular'], ['log', 'Logarithmic'], ['percent', 'Percent'], ['indexed', 'Indexed'],
  ] as const) {
    const option = el('option', '', label);
    option.value = value;
    scaleMode.appendChild(option);
  }
  scaleMode.value = appearance.scaleMode;
  body.appendChild(field('Price scale mode', scaleMode));

  const error = el('div', 'ochart-form-error');
  body.append(error, footer([
    makeButton({
      label: 'Reset to defaults',
      title: 'Reset to defaults',
      onClick: () => {
        for (const [key, input] of colorInputs) input.value = DEFAULT_APPEARANCE[key as 'background' | 'panel' | 'up' | 'down' | 'grid' | 'crosshair' | 'text'];
        showGrid.checked = DEFAULT_APPEARANCE.showGrid;
        autoScale.checked = DEFAULT_APPEARANCE.autoScale;
        invertScale.checked = DEFAULT_APPEARANCE.invertScale;
        crosshairMode.value = DEFAULT_APPEARANCE.crosshairMode;
        magnetMode.value = DEFAULT_APPEARANCE.magnetMode ?? 'off';
        scaleMode.value = DEFAULT_APPEARANCE.scaleMode;
        error.textContent = '';
        onApply(DEFAULT_APPEARANCE);
        handle.close();
      },
    }),
    makeButton({ label: 'Cancel', title: 'Cancel', onClick: () => handle.close() }),
    makeButton({
      className: 'ochart-btn ochart-btn-primary',
      label: 'Apply settings',
      title: 'Apply settings',
      onClick: () => {
        const color = (key: string): string => colorInputs.get(key)?.value ?? '#000000';
        const candidate: ChartAppearance = {
          background: color('background'),
          panel: color('panel'),
          up: color('up'),
          down: color('down'),
          grid: color('grid'),
          crosshair: color('crosshair'),
          text: color('text'),
          showGrid: showGrid.checked,
          crosshairMode: crosshairMode.value === 'magnet' ? 'magnet' : 'normal',
          scaleMode: scaleMode.value as PriceScaleMode,
          autoScale: autoScale.checked,
          invertScale: invertScale.checked,
          ...(magnetMode.value === 'off' || magnetMode.value === 'weak' || magnetMode.value === 'strong'
            ? {
              magnetMode: magnetMode.value,
              magnetStrength: magnetMode.value === 'off' ? 'weak' : magnetMode.value,
            }
            : {}),
        };
        const valid = validateAppearance(candidate);
        if (!valid) {
          error.textContent = 'Invalid colour or scale setting.';
          return;
        }
        onApply(valid);
        handle.close();
      },
    }),
  ]));
  const handle = layer.open('Chart settings', body);
  return handle;
}

export interface IndicatorDialogOptions {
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
}

export function openIndicatorDialog(layer: DialogLayer, options: IndicatorDialogOptions): DialogHandle {
  const body = el('div', 'ochart-dialog-body');
  const tabs = el('div', 'ochart-tabs');
  const panels = el('div', 'ochart-tab-panels');
  const studyPanel = el('div', 'ochart-tab-panel');
  const activePanel = el('div', 'ochart-tab-panel');
  const scriptPanel = el('div', 'ochart-tab-panel');
  panels.append(studyPanel, activePanel, scriptPanel);

  const activate = (name: 'studies' | 'active' | 'scripts'): void => {
    studyPanel.hidden = name !== 'studies';
    activePanel.hidden = name !== 'active';
    scriptPanel.hidden = name !== 'scripts';
    for (const [key, button] of tabButtons) button.classList.toggle('is-active', key === name);
  };
  const tabButtons = new Map<string, HTMLButtonElement>();
  for (const [key, label] of [['studies', 'Indicators'], ['active', 'Active'], ['scripts', 'Script editor']] as const) {
    const button = makeButton({ className: 'ochart-tab', label, title: label, onClick: () => activate(key) });
    tabButtons.set(key, button);
    tabs.appendChild(button);
  }

  // Studies tab
  const filter = el('input', 'ochart-input');
  filter.placeholder = 'Filter indicators…';
  filter.setAttribute('aria-label', 'Filter indicators');
  studyPanel.appendChild(filter);
  const pluginList = el('div', 'ochart-picker-list');
  const detail = el('div', 'ochart-study-form');
  studyPanel.append(pluginList, detail);
  let selectedPlugin: string | null = null;
  const studyError = el('div', 'ochart-form-error');

  function renderDetail(): void {
    clearChildren(detail);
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
          if (!error) handle.close();
        });
      },
    });
    // Preserve the documented Add indicator button title for existing running-app QA.
    const submit = editor.element.querySelector<HTMLButtonElement>('.ochart-btn-primary');
    if (submit) submit.title = 'Add selected indicator to the active chart';
    detail.append(editor.element, studyError);
  }

  function renderPlugins(): void {
    clearChildren(pluginList);
    const query = filter.value.trim().toLowerCase();
    const matches = options.plugins.filter((plugin) =>
      plugin.name.toLowerCase().includes(query) || plugin.id.toLowerCase().includes(query));
    if (matches.length === 0) pluginList.appendChild(el('div', 'ochart-empty', 'No indicators available'));
    for (const plugin of matches.slice(0, 60)) {
      const row = makeButton({
        className: plugin.id === selectedPlugin ? 'ochart-menu-row is-active' : 'ochart-menu-row',
        label: plugin.name,
        title: plugin.id,
        onClick: () => {
          selectedPlugin = plugin.id;
          renderPlugins();
          renderDetail();
        },
      });
      row.appendChild(el('span', 'ochart-muted', plugin.pane));
      pluginList.appendChild(row);
    }
  }
  filter.addEventListener('input', renderPlugins);
  renderPlugins();

  // Active tab
  function renderActive(): void {
    clearChildren(activePanel);
    const studies = options.getActiveStudies?.() ?? options.activeStudies;
    if (studies.length === 0) {
      activePanel.appendChild(el('div', 'ochart-empty', 'No active studies on this chart'));
      return;
    }
    for (const study of studies) {
      const row = el('div', 'ochart-object-row');
      row.append(el('span', 'ochart-object-name', study.pluginId));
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
      const isScript = /^(script-|pine-|python-)/.test(study.pluginId);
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
  for (const language of ['javascript', 'typescript', 'pine', 'python'] as const) {
    const option = el('option', '', language);
    option.value = language;
    languageSelect.appendChild(option);
  }
  const sourceArea = el('textarea', 'ochart-code-area');
  sourceArea.rows = 12;
  sourceArea.spellcheck = false;
  sourceArea.setAttribute('aria-label', 'Script source');
  sourceArea.placeholder = '// Original O-Chart indicator script';
  const scriptError = el('div', 'ochart-form-error');
  scriptPanel.append(
    field('Name', nameInput),
    field('Language', languageSelect),
    field('Source', sourceArea),
    scriptError,
    footer([
      makeButton({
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
      }),
    ]),
  );

  body.append(tabs, panels, footer([
    makeButton({ label: 'Close', title: 'Close', onClick: () => handle.close() }),
  ]));
  const handle = layer.open('Indicators & scripts', body, true);
  activate('studies');
  return handle;
}

export interface DrawingPropertiesPatch {
  readonly style: DrawingStyle;
  readonly anchors?: readonly DrawingAnchor[];
  readonly locked?: boolean;
  readonly hidden?: boolean;
  readonly zIndex?: number;
}

/** Optional store-aware extensions to the drawing properties editor. */
export interface DrawingPropertiesOptions {
  readonly anchors?: readonly DrawingAnchor[];
  readonly locked?: boolean;
  readonly hidden?: boolean;
  readonly zIndex?: number;
  readonly onApplyPatch?: (patch: DrawingPropertiesPatch) => void;
  readonly onToggleLock?: () => void;
  readonly onToggleHidden?: () => void;
  readonly onClone?: () => void;
  readonly onReorder?: (direction: ZOrderDirection) => void;
}

export function openDrawingPropertiesDialog(
  layer: DialogLayer,
  tool: string,
  style: DrawingStyle,
  onApply: (style: DrawingStyle) => void,
  onDelete: () => void,
  options?: DrawingPropertiesOptions,
): DialogHandle {
  const body = el('div', 'ochart-dialog-body');
  body.appendChild(el('div', 'ochart-muted', `Object: ${tool}`));
  const color = el('input');
  color.type = 'color';
  color.value = style.color;
  color.setAttribute('aria-label', 'Colour');
  const width = el('input', 'ochart-input');
  width.type = 'number';
  width.min = '1';
  width.max = '16';
  width.value = String(style.lineWidth);
  width.setAttribute('aria-label', 'Line width');
  const lineStyle = el('select', 'ochart-input');
  lineStyle.setAttribute('aria-label', 'Line style');
  for (const [value, label] of [['solid', 'Solid'], ['dashed', 'Dashed'], ['dotted', 'Dotted']] as const) {
    const option = el('option', '', label);
    option.value = value;
    lineStyle.appendChild(option);
  }
  lineStyle.value = style.lineStyle;
  const opacity = el('input', 'ochart-input');
  opacity.type = 'number';
  opacity.min = '0.1';
  opacity.max = '1';
  opacity.step = '0.1';
  opacity.value = String(style.opacity);
  opacity.setAttribute('aria-label', 'Opacity');
  const fontSize = el('input', 'ochart-input');
  fontSize.type = 'number';
  fontSize.min = '8';
  fontSize.max = '72';
  fontSize.value = String(style.fontSize ?? 12);
  fontSize.setAttribute('aria-label', 'Font size');
  const text = el('input', 'ochart-input');
  text.value = style.text ?? '';
  text.placeholder = 'Optional label';
  text.setAttribute('aria-label', 'Label text');
  const error = el('div', 'ochart-form-error');
  let handle: DialogHandle | null = null;

  const anchorInputs: { readonly time: HTMLInputElement; readonly price: HTMLInputElement }[] = [];
  if (options?.anchors && options.anchors.length > 0) {
    body.appendChild(el('div', 'ochart-muted', 'Data-space coordinates (UTC ms / price)'));
    options.anchors.forEach((anchor, index) => {
      const timeInput = el('input', 'ochart-input');
      timeInput.type = 'number';
      timeInput.step = 'any';
      timeInput.value = String(anchor.time);
      timeInput.setAttribute('aria-label', `Anchor ${index + 1} time`);
      const priceInput = el('input', 'ochart-input');
      priceInput.type = 'number';
      priceInput.step = 'any';
      priceInput.value = String(anchor.price);
      priceInput.setAttribute('aria-label', `Anchor ${index + 1} price`);
      anchorInputs.push({ time: timeInput, price: priceInput });
      body.append(field(`Anchor ${index + 1} time (UTC ms)`, timeInput), field(`Anchor ${index + 1} price`, priceInput));
    });
  }

  const locked = el('input');
  locked.type = 'checkbox';
  locked.checked = options?.locked === true;
  locked.setAttribute('aria-label', 'Locked');
  const hidden = el('input');
  hidden.type = 'checkbox';
  hidden.checked = options?.hidden === true;
  hidden.setAttribute('aria-label', 'Hidden');
  if (options?.onApplyPatch) {
    body.append(field('Locked', locked), field('Hidden', hidden));
  }

  const actions: HTMLElement[] = [];
  if (options?.onToggleLock) {
    actions.push(makeButton({
      label: options.locked === true ? 'Unlock' : 'Lock',
      title: options.locked === true ? 'Unlock drawing' : 'Lock drawing',
      onClick: () => { options.onToggleLock?.(); handle?.close(); },
    }));
  }
  if (options?.onToggleHidden) {
    actions.push(makeButton({
      label: options.hidden === true ? 'Show' : 'Hide',
      title: options.hidden === true ? 'Show drawing' : 'Hide drawing',
      onClick: () => { options.onToggleHidden?.(); handle?.close(); },
    }));
  }
  if (options?.onReorder) {
    actions.push(makeButton({ label: 'Bring forward', title: 'Bring drawing forward', onClick: () => { options.onReorder?.('forward'); handle?.close(); } }));
    actions.push(makeButton({ label: 'Send backward', title: 'Send drawing backward', onClick: () => { options.onReorder?.('backward'); handle?.close(); } }));
  }
  if (options?.onClone) {
    actions.push(makeButton({ label: 'Duplicate', title: 'Duplicate drawing', onClick: () => { options.onClone?.(); handle?.close(); } }));
  }
  actions.push(
    makeButton({ className: 'ochart-btn ochart-btn-danger', iconName: 'trash', label: 'Delete', title: 'Delete drawing', onClick: () => { onDelete(); handle?.close(); } }),
    makeButton({ label: 'Cancel', title: 'Cancel', onClick: () => handle?.close() }),
    makeButton({
      className: 'ochart-btn ochart-btn-primary',
      label: 'Apply',
      title: 'Apply drawing style',
      onClick: () => {
        const lineWidth = Number(width.value);
        const alpha = Number(opacity.value);
        const size = Number(fontSize.value);
        if (!Number.isFinite(lineWidth) || lineWidth < 1 || lineWidth > 16 ||
            !Number.isFinite(alpha) || alpha < 0.1 || alpha > 1 ||
            !Number.isFinite(size) || size < 8 || size > 72) {
          error.textContent = 'Width must be 1–16, opacity 0.1–1 and font size 8–72.';
          return;
        }
        const label = text.value.trim().slice(0, 2000);
        const next: DrawingStyle = {
          color: color.value,
          lineWidth: Math.floor(lineWidth),
          lineStyle: lineStyle.value === 'dashed' || lineStyle.value === 'dotted' ? lineStyle.value : 'solid',
          opacity: alpha,
          fontSize: Math.floor(size),
          ...(label.length > 0 ? { text: label } : {}),
        };
        let anchors: DrawingAnchor[] | undefined;
        if (anchorInputs.length > 0) {
          anchors = [];
          for (const input of anchorInputs) {
            const t = Number(input.time.value);
            const p = Number(input.price.value);
            if (!Number.isFinite(t) || !Number.isFinite(p)) {
              error.textContent = 'Anchor time and price must be finite numbers.';
              return;
            }
            anchors.push({ time: t, price: p });
          }
        }
        if (options?.onApplyPatch) {
          const patch: DrawingPropertiesPatch = {
            style: next,
            ...(anchors !== undefined ? { anchors } : {}),
            locked: locked.checked,
            hidden: hidden.checked,
          };
          options.onApplyPatch(patch);
        } else {
          onApply(next);
        }
        handle?.close();
      },
    }),
  );
  body.append(
    field('Colour', color),
    field('Line width', width),
    field('Line style', lineStyle),
    field('Opacity', opacity),
    field('Font size', fontSize),
    field('Label text', text),
    error,
    footer(actions),
  );
  handle = layer.open('Drawing properties', body);
  return handle;
}
