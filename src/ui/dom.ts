import type { IconName } from './icon-names.js';
import { icon } from './icons.js';

/** Small DOM construction helpers. User-supplied strings always go through textContent. */

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = '',
  value?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (value !== undefined) node.textContent = value;
  return node;
}

export interface ButtonOptions {
  readonly className?: string;
  readonly title: string;
  readonly iconName?: IconName;
  readonly label?: string;
  readonly pressed?: boolean;
  readonly onClick: () => void;
}

export function makeButton(options: ButtonOptions): HTMLButtonElement {
  const button = el('button', options.className ?? 'ochart-btn');
  button.type = 'button';
  button.title = options.title;
  button.setAttribute('aria-label', options.title);
  if (options.pressed !== undefined) button.setAttribute('aria-pressed', String(options.pressed));
  if (options.iconName) button.innerHTML = icon(options.iconName);
  if (options.label) {
    const label = el('span', 'ochart-btn-label', options.label);
    button.appendChild(label);
  }
  button.addEventListener('click', options.onClick);
  return button;
}

export function clearChildren(node: HTMLElement): void {
  while (node.firstChild) node.removeChild(node.firstChild);
}

/** Structural check avoids referencing DOM constructors in pure modules. */
export function isTypingTarget(target: unknown): boolean {
  if (!target || typeof target !== 'object') return false;
  const node = target as { tagName?: string; isContentEditable?: boolean };
  const tag = node.tagName?.toUpperCase() ?? '';
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || node.isContentEditable === true;
}

export function formatShortcutHint(combo: string): string {
  return combo.replace(/\+/g, ' + ');
}
