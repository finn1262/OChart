import type {
  DrawingAnchor, DrawingStyle, PriceScaleMode,
} from '../shared/types.js';
import type { ZOrderDirection } from '../chart/drawings.js';
import type { ChartAppearance } from './settings.js';
import { DEFAULT_APPEARANCE, validateAppearance } from './settings.js';
import { el, makeButton } from './dom.js';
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

/** Tools whose renderer draws style.text / style.fontSize. */
const TEXT_DRAWING_TOOLS: ReadonlySet<string> = new Set([
  'text', 'note', 'measure', 'info-line', 'price-range', 'regression-trend',
]);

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
  const supportsText = TEXT_DRAWING_TOOLS.has(tool);
  const styleLocked = options?.locked === true;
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
  if (styleLocked) {
    color.disabled = true;
    width.disabled = true;
    lineStyle.disabled = true;
    opacity.disabled = true;
    fontSize.disabled = true;
    text.disabled = true;
  }

  const anchorInputs: { readonly time: HTMLInputElement; readonly price: HTMLInputElement }[] = [];
  if (options?.anchors && options.anchors.length > 0) {
    body.appendChild(el('div', 'ochart-muted', 'Data-space coordinates (UTC ms / price)'));
    options.anchors.forEach((anchor, index) => {
      const timeInput = el('input', 'ochart-input');
      timeInput.type = 'number';
      timeInput.step = 'any';
      timeInput.value = String(anchor.time);
      timeInput.disabled = styleLocked;
      timeInput.setAttribute('aria-label', `Anchor ${index + 1} time`);
      const priceInput = el('input', 'ochart-input');
      priceInput.type = 'number';
      priceInput.step = 'any';
      priceInput.value = String(anchor.price);
      priceInput.disabled = styleLocked;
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
            (supportsText && (!Number.isFinite(size) || size < 8 || size > 72))) {
          error.textContent = 'Width must be 1–16, opacity 0.1–1 and font size 8–72.';
          return;
        }
        const label = text.value.trim().slice(0, 2000);
        const next: DrawingStyle = {
          color: color.value,
          lineWidth: Math.floor(lineWidth),
          lineStyle: lineStyle.value === 'dashed' || lineStyle.value === 'dotted' ? lineStyle.value : 'solid',
          opacity: alpha,
          ...(supportsText
            ? { fontSize: Math.floor(size), text: label }
            : {
                ...(style.fontSize !== undefined ? { fontSize: style.fontSize } : {}),
                ...(style.text !== undefined ? { text: style.text } : {}),
              }),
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
  );
  if (supportsText) body.append(field('Font size', fontSize), field('Label text', text));
  body.append(error, footer(actions));
  handle = layer.open('Drawing properties', body);
  return handle;
}
