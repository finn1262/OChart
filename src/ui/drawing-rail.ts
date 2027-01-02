import type { IconName } from './icon-names.js';
import type { MagnetMode } from '../chart/drawings.js';
import { icon } from './icons.js';
import { clearChildren, el, makeButton } from './dom.js';
import { SHORTCUT_BINDINGS, formatShortcut, parseShortcut, type ShortcutAction } from './shortcuts.js';
import {
  CURSOR_TOOL_ID, DRAWING_TOOLS, RAIL_ACTIONS, RAIL_GROUPS, RAIL_MAX_FAVORITES,
  drawingToolLabel, normalizeMagnetMode, normalizeRailFavorites, normalizeRailUsage,
  primaryToolForGroup, railFavoriteKind, railToolToEngineTool, sortIdsByUsage,
  type DrawingToolDef, type RailActionId, type RailFavoriteKind, type RailGroupDef, type RailGroupId,
} from './rail-model.js';

export {
  CURSOR_TOOL_ID, DRAWING_GROUP_LABELS, DRAWING_TOOLS, RAIL_ACTIONS, RAIL_GROUPS, RAIL_MAX_FAVORITES,
  drawingToolGroup, drawingToolIcon, drawingToolLabel, normalizeMagnetMode, railToolToEngineTool,
} from './rail-model.js';
export type { DrawingToolDef } from './rail-model.js';

/**
 * Left vertical O-Chart drawing rail.
 *
 * All 24 drawing tools stay reachable: Cursor is a single button, related tools live in
 * four flyout groups (trend lines, shapes & levels, annotations, price zones) and the
 * user can pin up to five tools/actions to the top. Actions (magnet, lock, hide, undo,
 * redo, properties, delete, stay mode) stay one click away. The rail never scrolls:
 * it fits a 1280x720 window with five pinned items.
 */

export interface RailState {
  readonly activeTool: string | null;
  readonly magnet: MagnetMode | boolean;
  readonly locked: boolean;
  readonly hidden: boolean;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** Pinned tool/action ids in display order. */
  readonly favorites?: readonly string[];
  /** Activation counters used to surface most-used tools first. */
  readonly usage?: Readonly<Record<string, number>>;
  /** Keep the active drawing tool armed after completing a drawing. */
  readonly stayInDrawingMode?: boolean;
}

export interface RailCallbacks {
  readonly onTool: (tool: string | null) => void;
  /** Receives the next explicit magnet mode; integrator maps it to controller.setMagnet. */
  readonly onMagnet: (mode: MagnetMode) => void;
  readonly onLock: () => void;
  readonly onHide: () => void;
  readonly onUndo: () => void;
  readonly onRedo: () => void;
  readonly onDelete: () => void;
  readonly onProperties: () => void;
  /** Toggles a pinned favourite (tool id or `action:<id>`). */
  readonly onToggleFavorite?: (id: string) => void;
  /** Toggles "stay in drawing mode". */
  readonly onStayMode?: () => void;
  /** Records a tool activation for most-used ordering. */
  readonly onToolUsed?: (toolId: string) => void;
}

export interface DrawingRailController {
  readonly element: HTMLElement;
  update(state: RailState): void;
}

function shortcutText(action?: string): string {
  if (!action) return '';
  const combo = SHORTCUT_BINDINGS[action as ShortcutAction]?.[0];
  if (!combo) return '';
  const spec = parseShortcut(combo);
  return spec ? formatShortcut(spec) : '';
}

function shortcutHint(action?: string): string {
  const text = shortcutText(action);
  return text.length > 0 ? ` (${text})` : '';
}

function toolTitle(tool: DrawingToolDef): string {
  return `${tool.label}${shortcutHint(tool.action)}`;
}

const MAGNET_CYCLE: readonly MagnetMode[] = ['off', 'weak', 'strong'];

const ACTION_ICON: Readonly<Record<RailActionId, IconName>> = {
  magnet: 'magnet', lock: 'lock', hide: 'eye', undo: 'undo', redo: 'redo',
  properties: 'sliders', delete: 'trash', stay: 'stay',
};

const ACTION_TITLE: Readonly<Record<RailActionId, string>> = {
  magnet: 'Magnet', lock: 'Lock all drawings', hide: 'Hide all drawings', undo: 'Undo',
  redo: 'Redo', properties: 'Drawing properties', delete: 'Delete selected drawing',
  stay: 'Stay in drawing mode',
};

type FlyoutKey = RailGroupId | 'favourites';

interface FlyoutRow {
  readonly row: HTMLElement;
  readonly button: HTMLButtonElement;
  readonly toolId: string;
}

interface FlyoutView {
  readonly panel: HTMLElement;
  readonly list: HTMLElement;
  readonly rows: Map<string, FlyoutRow>;
  children: HTMLElement[];
}

interface PinnedButton {
  readonly button: HTMLButtonElement;
  readonly kind: RailFavoriteKind;
  readonly id: string;
}

function hasDocumentListeners(): boolean {
  return typeof document !== 'undefined' && typeof document.addEventListener === 'function';
}

export function createDrawingRail(callbacks: RailCallbacks): DrawingRailController {
  const element = el('aside', 'ochart-rail');
  element.setAttribute('aria-label', 'Drawing tools');

  let current: RailState = {
    activeTool: null, magnet: 'off', locked: false, hidden: false, canUndo: false, canRedo: false,
    favorites: [], usage: {}, stayInDrawingMode: false,
  };
  let favorites: string[] = [];
  let usage: Record<string, number> = {};
  let favoriteKey = '';
  let orderKey = '';
  let currentMagnet: MagnetMode = 'off';
  let openFlyoutId: FlyoutKey | null = null;
  let openTrigger: HTMLButtonElement | null = null;

  const pinnedSection = el('div', 'ochart-rail-pinned');
  pinnedSection.hidden = true;
  element.appendChild(pinnedSection);
  let pinnedButtons: PinnedButton[] = [];

  // --- Cursor --------------------------------------------------------------
  const cursorButton = makeButton({
    className: 'ochart-rail-btn ochart-rail-single',
    iconName: 'cursor',
    title: `Cursor (Alt+Q)`,
    pressed: true,
    onClick: () => activateTool(CURSOR_TOOL_ID),
  });
  cursorButton.dataset.toolId = CURSOR_TOOL_ID;
  element.appendChild(cursorButton);

  // --- Flyout panels (appended after the buttons so primary buttons win title lookups) ---
  const flyoutPanels = new Map<FlyoutKey, FlyoutView>();
  const triggers = new Map<FlyoutKey, HTMLButtonElement>();

  function toolShortcutNode(action?: string): HTMLElement | null {
    const text = shortcutText(action);
    return text.length > 0 ? el('kbd', 'ochart-kbd', text) : null;
  }

  const pinButtons = new Map<string, HTMLButtonElement[]>();

  function buildPinButton(id: string, label: string): HTMLButtonElement {
    const pinned = favorites.includes(id);
    const pin = makeButton({
      className: 'ochart-pin-btn',
      iconName: pinned ? 'starFilled' : 'star',
      title: pinned ? `Unpin ${label}` : `Pin ${label} to favourites`,
      pressed: pinned,
      onClick: () => {
        callbacks.onToggleFavorite?.(id);
      },
    });
    pin.dataset.pinId = id;
    const list = pinButtons.get(id) ?? [];
    list.push(pin);
    pinButtons.set(id, list);
    return pin;
  }

  function buildFlyoutPanel(key: FlyoutKey, label: string, hint: string): FlyoutView {
    const panel = el('div', 'ochart-rail-flyout');
    panel.hidden = true;
    panel.dataset.railFlyoutPanel = key;
    panel.setAttribute('role', 'menu');
    panel.setAttribute('aria-label', key === 'favourites' ? 'Pinned favourites' : label);
    const title = el('div', 'ochart-rail-flyout-title', label);
    const hintEl = el('div', 'ochart-rail-flyout-hint', hint);
    const list = el('div', 'ochart-rail-flyout-list');
    panel.append(title, hintEl, list);
    panel.addEventListener('keydown', (event) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'ArrowDown' && key !== 'ArrowUp' && key !== 'Home' && key !== 'End') return;
      const items = Array.from(panel.querySelectorAll<HTMLButtonElement>('.ochart-rail-flyout-item'));
      if (items.length === 0) return;
      event.preventDefault();
      const active = typeof document !== 'undefined' ? document.activeElement : null;
      const index = items.indexOf(active as HTMLButtonElement);
      const next = key === 'Home' ? 0 : key === 'End' ? items.length - 1
        : index < 0 ? 0 : (index + (key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
      items[next]?.focus?.();
    });
    element.appendChild(panel);
    const view: FlyoutView = { panel, list, rows: new Map(), children: [] };
    flyoutPanels.set(key, view);
    return view;
  }

  function renderGroupFlyout(group: RailGroupDef): void {
    const view = flyoutPanels.get(group.id);
    if (!view) return;
    clearChildren(view.list);
    view.rows.clear();
    view.children = [];
    const ordered = sortIdsByUsage(group.tools, usage);
    ordered.forEach((toolId, index) => {
      const tool = DRAWING_TOOLS.find((item) => item.id === toolId);
      if (!tool) return;
      const row = el('div', 'ochart-rail-flyout-row');
      const button = makeButton({
        className: 'ochart-rail-flyout-item',
        iconName: tool.iconName,
        label: tool.label,
        title: toolTitle(tool),
        onClick: () => {
          activateTool(tool.id);
          closeFlyout(false);
        },
      });
      button.dataset.toolId = tool.id;
      button.dataset.railFlyoutItem = tool.id;
      button.setAttribute('role', 'menuitemradio');
      const kbd = toolShortcutNode(tool.action);
      if (kbd) button.appendChild(kbd);
      if (index === 0) row.classList.toggle('is-most-used', true);
      const pin = buildPinButton(tool.id, tool.label);
      row.append(button, pin);
      view.list.appendChild(row);
      view.rows.set(tool.id, { row, button, toolId: tool.id });
      view.children.push(row);
    });
  }

  function renderFavouritesFlyout(): void {
    const view = flyoutPanels.get('favourites');
    if (!view) return;
    clearChildren(view.list);
    view.children = [];
    const sectionTitle = (text: string): HTMLElement => el('div', 'ochart-rail-flyout-section', text);
    for (const group of RAIL_GROUPS) {
      view.list.appendChild(sectionTitle(group.label));
      for (const toolId of group.tools) {
        const tool = DRAWING_TOOLS.find((item) => item.id === toolId);
        if (!tool) continue;
        const row = el('div', 'ochart-rail-flyout-row');
        const button = makeButton({
          className: 'ochart-rail-flyout-item',
          iconName: tool.iconName,
          label: tool.label,
          title: toolTitle(tool),
          onClick: () => {
            activateTool(tool.id);
            closeFlyout(false);
          },
        });
        button.dataset.railPinRow = tool.id;
        const kbd = toolShortcutNode(tool.action);
        if (kbd) button.appendChild(kbd);
        const pin = buildPinButton(tool.id, tool.label);
        row.append(button, pin);
        view.list.appendChild(row);
        view.children.push(row);
      }
    }
    view.list.appendChild(sectionTitle('Rail actions'));
    for (const action of RAIL_ACTIONS) {
      const id = `action:${action.id}`;
      const row = el('div', 'ochart-rail-flyout-row ochart-rail-flyout-row-action');
      row.appendChild(el('span', 'ochart-rail-flyout-label', action.label));
      const pin = buildPinButton(id, action.label);
      row.appendChild(pin);
      view.list.appendChild(row);
      view.children.push(row);
    }
  }

  // --- Group split buttons ---------------------------------------------------
  const groupPrimary = new Map<RailGroupId, string>();
  const groupButtons = new Map<RailGroupId, HTMLButtonElement>();
  for (const group of RAIL_GROUPS) {
    const wrapper = el('div', 'ochart-rail-group');
    const defaultTool = DRAWING_TOOLS.find((tool) => tool.id === group.defaultTool) ?? DRAWING_TOOLS[1]!;
    groupPrimary.set(group.id, group.defaultTool);
    const mainButton = makeButton({
      className: 'ochart-rail-btn ochart-rail-group-btn',
      iconName: defaultTool.iconName,
      title: toolTitle(defaultTool),
      pressed: false,
      onClick: () => {
        const primary = groupPrimary.get(group.id) ?? group.defaultTool;
        closeFlyout(false);
        activateTool(primary);
      },
    });
    mainButton.dataset.toolId = group.defaultTool;
    mainButton.dataset.railGroup = group.id;
    const moreButton = makeButton({
      className: 'ochart-rail-more',
      iconName: 'chevronRight',
      title: `More ${group.label} tools`,
      onClick: () => toggleFlyout(group.id, moreButton),
    });
    moreButton.dataset.railFlyout = group.id;
    moreButton.setAttribute('aria-haspopup', 'menu');
    moreButton.setAttribute('aria-expanded', 'false');
    wrapper.append(mainButton, moreButton);
    element.appendChild(wrapper);
    triggers.set(group.id, moreButton);
    groupButtons.set(group.id, mainButton);
    buildFlyoutPanel(group.id, group.label, 'Click to draw · star to pin');
    renderGroupFlyout(group);
  }

  // --- Fixed rail actions ------------------------------------------------------
  element.appendChild(el('div', 'ochart-rail-sep'));

  const magnetButton = makeButton({
    className: 'ochart-rail-btn',
    iconName: 'magnet',
    title: 'Magnet: off (Ctrl+Alt+M)',
    pressed: false,
    onClick: () => cycleMagnet(),
  });
  magnetButton.dataset.magnetMode = 'off';
  const lockButton = makeButton({
    className: 'ochart-rail-btn', iconName: 'lock', title: 'Lock all drawings (Ctrl+Alt+L)', pressed: false,
    onClick: () => { closeFlyout(false); callbacks.onLock(); },
  });
  const hideButton = makeButton({
    className: 'ochart-rail-btn', iconName: 'eye', title: 'Hide all drawings (Ctrl+Alt+H)', pressed: false,
    onClick: () => { closeFlyout(false); callbacks.onHide(); },
  });
  element.append(magnetButton, lockButton, hideButton);
  element.appendChild(el('div', 'ochart-rail-sep'));

  const undoButton = makeButton({
    className: 'ochart-rail-btn', iconName: 'undo', title: 'Undo (Ctrl+Z)',
    onClick: () => { closeFlyout(false); callbacks.onUndo(); },
  });
  const redoButton = makeButton({
    className: 'ochart-rail-btn', iconName: 'redo', title: 'Redo (Ctrl+Y)',
    onClick: () => { closeFlyout(false); callbacks.onRedo(); },
  });
  const propertiesButton = makeButton({
    className: 'ochart-rail-btn', iconName: 'sliders', title: 'Drawing properties',
    onClick: () => { closeFlyout(false); callbacks.onProperties(); },
  });
  const deleteButton = makeButton({
    className: 'ochart-rail-btn ochart-rail-danger', iconName: 'trash', title: 'Delete selected drawing (Delete)',
    onClick: () => { closeFlyout(false); callbacks.onDelete(); },
  });
  const stayButton = makeButton({
    className: 'ochart-rail-btn ochart-rail-stay', iconName: 'stay', title: 'Stay in drawing mode', pressed: false,
    onClick: () => {
      closeFlyout(false);
      callbacks.onStayMode?.();
    },
  });
  stayButton.dataset.railStay = 'true';
  element.append(undoButton, redoButton, propertiesButton, deleteButton, stayButton);

  // Pin manager trigger + flyout
  const favouritesButton = makeButton({
    className: 'ochart-rail-btn ochart-rail-favourites',
    iconName: 'star',
    title: 'Edit pinned favourites',
    onClick: () => toggleFlyout('favourites', favouritesButton),
  });
  favouritesButton.dataset.railFlyout = 'favourites';
  favouritesButton.setAttribute('aria-haspopup', 'menu');
  favouritesButton.setAttribute('aria-expanded', 'false');
  triggers.set('favourites', favouritesButton);
  element.appendChild(favouritesButton);
  buildFlyoutPanel('favourites', 'Pinned favourites', `Pin up to ${RAIL_MAX_FAVORITES} tools or actions`);
  renderFavouritesFlyout();

  // --- Behaviour -------------------------------------------------------------
  function cycleMagnet(): void {
    const next = MAGNET_CYCLE[(MAGNET_CYCLE.indexOf(currentMagnet) + 1) % MAGNET_CYCLE.length] ?? 'off';
    currentMagnet = next;
    callbacks.onMagnet(next);
  }

  function activateTool(toolId: string): void {
    closeFlyout(false);
    callbacks.onToolUsed?.(toolId);
    callbacks.onTool(railToolToEngineTool(toolId));
  }

  function runAction(actionId: RailActionId): void {
    switch (actionId) {
      case 'magnet': cycleMagnet(); return;
      case 'lock': closeFlyout(false); callbacks.onLock(); return;
      case 'hide': closeFlyout(false); callbacks.onHide(); return;
      case 'undo': closeFlyout(false); callbacks.onUndo(); return;
      case 'redo': closeFlyout(false); callbacks.onRedo(); return;
      case 'properties': closeFlyout(false); callbacks.onProperties(); return;
      case 'delete': closeFlyout(false); callbacks.onDelete(); return;
      case 'stay': closeFlyout(false); callbacks.onStayMode?.(); return;
    }
  }

  function openFlyout(key: FlyoutKey, trigger: HTMLButtonElement): void {
    closeFlyout(false);
    const view = flyoutPanels.get(key);
    if (!view) return;
    openFlyoutId = key;
    openTrigger = trigger;
    trigger.setAttribute('aria-expanded', 'true');
    view.panel.hidden = false;
    try {
      if (typeof window !== 'undefined' && typeof element.getBoundingClientRect === 'function'
        && typeof trigger.getBoundingClientRect === 'function') {
        const railRect = element.getBoundingClientRect();
        const triggerRect = trigger.getBoundingClientRect();
        const panelHeight = view.panel.offsetHeight || 0;
        const viewportHeight = window.innerHeight || 0;
        const desired = triggerRect.top - railRect.top;
        const maxTop = viewportHeight > 0 ? Math.max(4, viewportHeight - railRect.top - panelHeight - 8) : desired;
        view.panel.style.top = `${Math.max(4, Math.min(desired, maxTop))}px`;
      }
    } catch {
      // Positioning is cosmetic; the flyout still renders next to the rail.
    }
    const first = view.panel.querySelector<HTMLButtonElement>('.ochart-rail-flyout-item');
    try {
      first?.focus?.();
    } catch {
      // Focus moves best-effort.
    }
  }

  function closeFlyout(restoreFocus: boolean): void {
    if (openFlyoutId === null) return;
    const view = flyoutPanels.get(openFlyoutId);
    if (view) view.panel.hidden = true;
    const trigger = openTrigger;
    if (trigger) {
      trigger.setAttribute('aria-expanded', 'false');
      if (restoreFocus) {
        try {
          trigger.focus?.();
        } catch {
          // Focus moves best-effort.
        }
      }
    }
    openFlyoutId = null;
    openTrigger = null;
  }

  function toggleFlyout(key: FlyoutKey, trigger: HTMLButtonElement): void {
    if (openFlyoutId === key) {
      closeFlyout(false);
      return;
    }
    openFlyout(key, trigger);
  }

  if (hasDocumentListeners()) {
    document.addEventListener('pointerdown', (event) => {
      if (openFlyoutId === null) return;
      const target = (event as PointerEvent).target as Node | null;
      if (target && typeof element.contains === 'function' && element.contains(target)) return;
      closeFlyout(false);
    }, true);
    document.addEventListener('keydown', (event) => {
      if (openFlyoutId === null) return;
      if ((event as KeyboardEvent).key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      closeFlyout(true);
    }, true);
  }

  // --- State sync ------------------------------------------------------------
  function setPressed(button: HTMLButtonElement, pressed: boolean): void {
    button.classList.toggle('is-active', pressed);
    button.setAttribute('aria-pressed', String(pressed));
  }

  function renderPinned(): void {
    clearChildren(pinnedSection);
    pinnedButtons = [];
    pinnedSection.hidden = favorites.length === 0;
    for (const id of favorites) {
      const kind = railFavoriteKind(id);
      if (!kind) continue;
      let button: HTMLButtonElement;
      if (kind.kind === 'tool') {
        const tool = DRAWING_TOOLS.find((item) => item.id === kind.toolId);
        if (!tool) continue;
        button = makeButton({
          className: 'ochart-rail-btn ochart-rail-pinned-btn',
          iconName: tool.iconName,
          title: `${toolTitle(tool)} (pinned)`,
          pressed: false,
          onClick: () => activateTool(tool.id),
        });
        button.dataset.pinnedId = `tool:${tool.id}`;
        button.dataset.toolId = tool.id;
      } else {
        const actionId = kind.actionId;
        button = makeButton({
          className: 'ochart-rail-btn ochart-rail-pinned-btn',
          iconName: ACTION_ICON[actionId],
          title: `${ACTION_TITLE[actionId]} (pinned)`,
          pressed: false,
          onClick: () => runAction(actionId),
        });
        button.dataset.pinnedId = id;
        if (actionId === 'magnet') button.dataset.magnetMode = 'off';
      }
      pinnedButtons.push({ button, kind, id });
      pinnedSection.appendChild(button);
    }
  }

  function syncPinButtons(): void {
    for (const [id, pins] of pinButtons) {
      const pinned = favorites.includes(id);
      const kind = railFavoriteKind(id);
      const label = kind?.kind === 'tool' ? drawingToolLabel(kind.toolId)
        : kind?.kind === 'action' ? ACTION_TITLE[kind.actionId] : id;
      for (const pin of pins) {
        pin.innerHTML = icon(pinned ? 'starFilled' : 'star');
        pin.title = pinned ? `Unpin ${label}` : `Pin ${label} to favourites`;
        pin.setAttribute('aria-label', pin.title);
        pin.setAttribute('aria-pressed', String(pinned));
        pin.classList.toggle('is-active', pinned);
      }
    }
  }

  function syncPinnedStates(active: string): void {
    for (const pin of pinnedButtons) {
      const { button, kind } = pin;
      if (kind.kind === 'tool') {
        setPressed(button, active === kind.toolId);
        continue;
      }
      switch (kind.actionId) {
        case 'magnet':
          setPressed(button, currentMagnet !== 'off');
          button.title = `Magnet: ${currentMagnet} (Ctrl+Alt+M) (pinned)`;
          button.setAttribute('aria-label', button.title);
          if (button.dataset.magnetMode !== undefined) button.dataset.magnetMode = currentMagnet;
          break;
        case 'lock': setPressed(button, current.locked); break;
        case 'hide': setPressed(button, current.hidden); break;
        case 'stay': setPressed(button, current.stayInDrawingMode === true); break;
        case 'undo': button.disabled = !current.canUndo; break;
        case 'redo': button.disabled = !current.canRedo; break;
        default: break;
      }
    }
  }

  return {
    element,
    update(state) {
      current = state;
      const active = state.activeTool === null ? CURSOR_TOOL_ID : state.activeTool;
      const nextFavorites = normalizeRailFavorites(state.favorites ?? []);
      const nextUsage = normalizeRailUsage(state.usage ?? {});
      favorites = nextFavorites;
      usage = nextUsage;
      const nextFavoriteKey = nextFavorites.join('|');
      const nextOrderKey = Object.entries(nextUsage)
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([id, count]) => `${id}:${count}`)
        .join('|');

      if (nextFavoriteKey !== favoriteKey) {
        favoriteKey = nextFavoriteKey;
        renderPinned();
        syncPinButtons();
      }
      const orderChanged = nextOrderKey !== orderKey;
      if (orderChanged) orderKey = nextOrderKey;

      // Cursor
      setPressed(cursorButton, active === CURSOR_TOOL_ID);

      // Group split buttons and flyouts
      for (const group of RAIL_GROUPS) {
        const view = flyoutPanels.get(group.id);
        const mainButton = groupButtons.get(group.id);
        if (!mainButton || !view) continue;
        const inGroup = group.tools.includes(active);
        const primary = inGroup ? active : primaryToolForGroup(group, usage);
        groupPrimary.set(group.id, primary);
        const def = DRAWING_TOOLS.find((tool) => tool.id === primary) ?? DRAWING_TOOLS[1]!;
        mainButton.dataset.toolId = primary;
        mainButton.innerHTML = icon(def.iconName);
        const title = toolTitle(def);
        mainButton.title = title;
        mainButton.setAttribute('aria-label', title);
        setPressed(mainButton, inGroup);

        if (orderChanged || view.rows.size === 0) renderGroupFlyout(group);
        for (const [toolId, row] of view.rows) {
          const isActive = toolId === active;
          row.button.classList.toggle('is-active', isActive);
          row.button.setAttribute('aria-checked', String(isActive));
          row.row.classList.toggle('is-active', isActive);
        }
      }

      // Actions
      const magnet = normalizeMagnetMode(state.magnet);
      currentMagnet = magnet;
      magnetButton.dataset.magnetMode = magnet;
      magnetButton.title = `Magnet: ${magnet} (Ctrl+Alt+M)`;
      setPressed(magnetButton, magnet !== 'off');
      setPressed(lockButton, state.locked);
      setPressed(hideButton, state.hidden);
      setPressed(stayButton, state.stayInDrawingMode === true);
      undoButton.disabled = !state.canUndo;
      redoButton.disabled = !state.canRedo;
      syncPinnedStates(active);
    },
  };
}
