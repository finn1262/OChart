import type {
  DrawingAnchor, DrawingStyle, PriceScaleMode,
} from '../shared/types.js';
import type { ZOrderDirection } from '../chart/drawings.js';
import type { ChartAppearance } from './settings.js';
import { DEFAULT_APPEARANCE, validateAppearance } from './settings.js';
import { RAIL_ACTIONS, RAIL_MAX_FAVORITES, drawingToolLabel, railFavoriteKind, toggleRailFavorite } from './rail-model.js';
import { clearChildren, el, makeButton } from './dom.js';
import {
  openIndicatorManagerDialog, type IndicatorManagerOptions,
} from './indicator-dialog.js';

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

function wideField(label: string, control: HTMLElement): HTMLElement {
  const row = el('label', 'ochart-field ochart-field-wide');
  row.appendChild(el('span', 'ochart-field-label', label));
  row.appendChild(control);
  return row;
}

function footer(actions: readonly HTMLElement[]): HTMLElement {
  const bar = el('div', 'ochart-dialog-footer');
  bar.append(...actions);
  return bar;
}

function sectionTitle(text: string): HTMLElement {
  return el('div', 'ochart-section-title', text);
}

type ColorKey = 'background' | 'panel' | 'up' | 'down' | 'grid' | 'crosshair' | 'text';
const COLOR_FIELDS: readonly (readonly [ColorKey, string])[] = [
  ['background', 'Chart background'], ['panel', 'Panel surface'], ['up', 'Rising bars'],
  ['down', 'Falling bars'], ['grid', 'Grid lines'], ['crosshair', 'Crosshair'], ['text', 'Text'],
];

function favoriteLabel(id: string): string {
  const kind = railFavoriteKind(id);
  if (!kind) return id;
  if (kind.kind === 'tool') return drawingToolLabel(kind.toolId);
  return RAIL_ACTIONS.find((action) => action.id === kind.actionId)?.label ?? kind.actionId;
}

export function openSettingsDialog(
  layer: DialogLayer,
  appearance: ChartAppearance,
  onApply: (next: ChartAppearance) => void,
  onResetWorkspace?: () => void,
): DialogHandle {
  const body = el('div', 'ochart-dialog-body ochart-settings-body');

  body.appendChild(sectionTitle('Colours'));
  const grid = el('div', 'ochart-settings-grid ochart-colour-grid');
  const colorInputs = new Map<ColorKey, HTMLInputElement>();
  for (const [key, label] of COLOR_FIELDS) {
    const input = el('input');
    input.type = 'color';
    input.value = appearance[key];
    input.setAttribute('aria-label', label);
    colorInputs.set(key, input);
    grid.appendChild(field(label, input));
  }
  body.appendChild(grid);

  body.appendChild(sectionTitle('Chart'));
  const chartGrid = el('div', 'ochart-settings-grid');

  const showGrid = el('input');
  showGrid.type = 'checkbox';
  showGrid.checked = appearance.showGrid;
  const autoScale = el('input');
  autoScale.type = 'checkbox';
  autoScale.checked = appearance.autoScale;
  const invertScale = el('input');
  invertScale.type = 'checkbox';
  invertScale.checked = appearance.invertScale;

  const crosshairMode = el('select', 'ochart-input');
  for (const [value, label] of [['normal', 'Free crosshair'], ['magnet', 'Magnet to OHLC']] as const) {
    const option = el('option', '', label);
    option.value = value;
    crosshairMode.appendChild(option);
  }
  crosshairMode.value = appearance.crosshairMode;

  const magnetMode = el('select', 'ochart-input');
  magnetMode.setAttribute('aria-label', 'Magnet mode');
  for (const [value, label] of [['off', 'Off'], ['weak', 'Weak'], ['strong', 'Strong']] as const) {
    const option = el('option', '', label);
    option.value = value;
    magnetMode.appendChild(option);
  }
  magnetMode.value = appearance.magnetMode ?? 'off';

  const scaleMode = el('select', 'ochart-input');
  for (const [value, label] of [
    ['regular', 'Regular'], ['log', 'Logarithmic'], ['percent', 'Percent'], ['indexed', 'Indexed'],
  ] as const) {
    const option = el('option', '', label);
    option.value = value;
    scaleMode.appendChild(option);
  }
  scaleMode.value = appearance.scaleMode;

  chartGrid.append(
    field('Show chart grid', showGrid),
    field('Auto price scale', autoScale),
    field('Invert price scale', invertScale),
    field('Crosshair mode', crosshairMode),
    field('Magnet mode', magnetMode),
    field('Price scale mode', scaleMode),
  );
  body.appendChild(chartGrid);

  body.appendChild(sectionTitle('Drawing & workspace'));
  const stayMode = el('input');
  stayMode.type = 'checkbox';
  stayMode.checked = appearance.stayInDrawingMode === true;
  body.appendChild(field('Stay in drawing mode', stayMode));
  body.appendChild(el('div', 'ochart-settings-note',
    'Keeps the active drawing tool armed after each drawing until you press Esc or pick Cursor.'));

  let localFavorites: string[] = [...(appearance.railFavorites ?? [])];
  const pinsBox = el('div', 'ochart-settings-pins');
  const pinsRow = el('div', 'ochart-settings-pins-row');
  pinsRow.append(el('span', 'ochart-field-label', 'Pinned tools'), pinsBox);
  body.appendChild(pinsRow);
  const renderPins = (): void => {
    clearChildren(pinsBox);
    if (localFavorites.length === 0) {
      pinsBox.appendChild(el('span', 'ochart-settings-note', `None pinned. Star a tool in a rail flyout to pin it here (up to ${RAIL_MAX_FAVORITES}).`));
      return;
    }
    for (const id of localFavorites) {
      const chip = el('span', 'ochart-pin-chip');
      chip.appendChild(el('span', 'ochart-pin-chip-label', favoriteLabel(id)));
      chip.appendChild(makeButton({
        className: 'ochart-icon-btn ochart-pin-chip-remove',
        iconName: 'close',
        title: `Unpin ${favoriteLabel(id)}`,
        onClick: () => {
          localFavorites = toggleRailFavorite(localFavorites, id);
          renderPins();
        },
      }));
      pinsBox.appendChild(chip);
    }
  };
  renderPins();

  const error = el('div', 'ochart-form-error');
  const cancel = makeButton({ label: 'Cancel', title: 'Cancel', onClick: () => handle.close() });
  const reset = makeButton({
    label: 'Reset to defaults',
    title: 'Reset to defaults',
    onClick: () => {
      for (const [key, input] of colorInputs) input.value = DEFAULT_APPEARANCE[key];
      showGrid.checked = DEFAULT_APPEARANCE.showGrid;
      autoScale.checked = DEFAULT_APPEARANCE.autoScale;
      invertScale.checked = DEFAULT_APPEARANCE.invertScale;
      crosshairMode.value = DEFAULT_APPEARANCE.crosshairMode;
      magnetMode.value = DEFAULT_APPEARANCE.magnetMode ?? 'off';
      scaleMode.value = DEFAULT_APPEARANCE.scaleMode;
      stayMode.checked = DEFAULT_APPEARANCE.stayInDrawingMode === true;
      localFavorites = [...(DEFAULT_APPEARANCE.railFavorites ?? [])];
      error.textContent = '';
      onApply(DEFAULT_APPEARANCE);
      onResetWorkspace?.();
      handle.close();
    },
  });
  const apply = makeButton({
    className: 'ochart-btn ochart-btn-primary',
    label: 'Apply settings',
    title: 'Apply settings',
    onClick: () => {
      const color = (key: ColorKey): string => colorInputs.get(key)?.value ?? '#000000';
      const candidate: ChartAppearance = {
        ...appearance,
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
        stayInDrawingMode: stayMode.checked,
        railFavorites: [...localFavorites],
      };
      const valid = validateAppearance(candidate);
      if (!valid) {
        error.textContent = 'Invalid colour or scale setting.';
        return;
      }
      onApply(valid);
      handle.close();
    },
  });
  const footerBar = footer([
    reset,
    el('div', 'ochart-footer-spacer'),
    cancel,
    apply,
  ]);
  body.append(error, footerBar);
  const handle = layer.open('Chart settings', body);
  return handle;
}

export type { IndicatorManagerOptions as IndicatorDialogOptions } from './indicator-dialog.js';

/** Opens the indicators & scripts manager (picker, active studies, script editor). */
export function openIndicatorDialog(layer: DialogLayer, options: IndicatorManagerOptions): DialogHandle {
  return openIndicatorManagerDialog(layer, options);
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
  const body = el('div', 'ochart-dialog-body ochart-properties-body');
  const summary = el('div', 'ochart-dialog-subtitle');
  summary.append(el('span', 'ochart-object-flag', tool), el('span', 'ochart-muted', ' Data-space drawing'));
  body.appendChild(summary);

  // --- Style ----------------------------------------------------------------
  body.appendChild(sectionTitle('Style'));
  const color = el('input');
  color.type = 'color';
  color.value = style.color;
  color.setAttribute('aria-label', 'Colour');
  const width = el('input', 'ochart-input');
  width.type = 'number';
  width.min = '1';
  width.max = '16';
  width.step = '1';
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
  const styleGrid = el('div', 'ochart-settings-grid');
  styleGrid.append(
    field('Colour', color),
    field('Line width', width),
    field('Line style', lineStyle),
    field('Opacity', opacity),
  );
  body.appendChild(styleGrid);

  // --- Label ----------------------------------------------------------------
  body.appendChild(sectionTitle('Label'));
  const fontSize = el('input', 'ochart-input');
  fontSize.type = 'number';
  fontSize.min = '8';
  fontSize.max = '72';
  fontSize.step = '1';
  fontSize.value = String(style.fontSize ?? 12);
  fontSize.setAttribute('aria-label', 'Font size');
  const text = el('input', 'ochart-input');
  text.value = style.text ?? '';
  text.placeholder = 'Optional label';
  text.setAttribute('aria-label', 'Label text');
  body.append(field('Font size', fontSize), wideField('Label text', text));

  // --- State (lock / hide) ------------------------------------------------------
  const locked = el('input');
  locked.type = 'checkbox';
  locked.checked = options?.locked === true;
  locked.setAttribute('aria-label', 'Locked');
  const hidden = el('input');
  hidden.type = 'checkbox';
  hidden.checked = options?.hidden === true;
  hidden.setAttribute('aria-label', 'Hidden');
  if (options?.onApplyPatch) {
    body.appendChild(sectionTitle('State'));
    const stateGrid = el('div', 'ochart-settings-grid');
    stateGrid.append(field('Locked', locked), field('Hidden', hidden));
    body.appendChild(stateGrid);
  }

  // --- Data-space coordinates ---------------------------------------------------
  const anchorInputs: { readonly time: HTMLInputElement; readonly price: HTMLInputElement }[] = [];
  if (options?.anchors && options.anchors.length > 0) {
    body.appendChild(sectionTitle('Data-space coordinates (UTC ms / price)'));
    const anchorGrid = el('div', 'ochart-anchor-grid');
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
      const row = el('div', 'ochart-anchor-row');
      row.append(
        el('span', 'ochart-anchor-label', `Anchor ${index + 1}`),
        field('Time (UTC ms)', timeInput),
        field('Price', priceInput),
      );
      anchorGrid.appendChild(row);
    });
    body.appendChild(anchorGrid);
  }

  // --- Secondary object actions ---------------------------------------------------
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
  if (actions.length > 0) {
    body.appendChild(sectionTitle('Object actions'));
    const actionRow = el('div', 'ochart-property-actions');
    actionRow.append(...actions);
    body.appendChild(actionRow);
  }

  const error = el('div', 'ochart-form-error');
  const deleteButton = makeButton({
    className: 'ochart-btn ochart-btn-danger', iconName: 'trash', label: 'Delete', title: 'Delete drawing',
    onClick: () => { onDelete(); handle?.close(); },
  });
  const cancel = makeButton({ label: 'Cancel', title: 'Cancel', onClick: () => handle?.close() });
  const applyButton = makeButton({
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
  });
  let handle: DialogHandle | null = null;
  body.append(
    error,
    footer([deleteButton, el('div', 'ochart-footer-spacer'), cancel, applyButton]),
  );
  handle = layer.open('Drawing properties', body);
  return handle;
}
