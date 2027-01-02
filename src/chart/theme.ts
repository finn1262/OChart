/** O-Chart dark palette derived from one appearance record (own design; no third-party branding). */

export interface ChartColors {
  readonly background: string;
  readonly panel: string;
  readonly up: string;
  readonly down: string;
  readonly grid: string;
  readonly crosshair: string;
  readonly text: string;
}

export interface ChartTheme {
  readonly background: string;
  readonly panel: string;
  readonly grid: string;
  readonly border: string;
  readonly text: string;
  readonly muted: string;
  readonly up: string;
  readonly down: string;
  readonly volumeUp: string;
  readonly volumeDown: string;
  readonly crosshair: string;
  readonly crosshairLabelBg: string;
  readonly crosshairSync: string;
  readonly selection: string;
  readonly font: string;
}

const HEX = /^#[0-9a-fA-F]{6}$/;

function rgba(color: string, alpha: number): string {
  const hex = HEX.test(color) ? color : '#000000';
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/** Derives every Canvas2D colour role from the persisted appearance colours. */
export function chartThemeFromColors(colors: ChartColors): ChartTheme {
  return {
    background: colors.background,
    panel: colors.panel,
    grid: colors.grid,
    border: '#263446',
    text: colors.text,
    muted: '#8d9cae',
    up: colors.up,
    down: colors.down,
    volumeUp: rgba(colors.up, 0.38),
    volumeDown: rgba(colors.down, 0.38),
    crosshair: colors.crosshair,
    crosshairLabelBg: '#202b39',
    crosshairSync: rgba(colors.crosshair, 0.75),
    selection: '#f0a948',
    font: '11px ui-monospace, SFMono-Regular, Menlo, monospace',
  };
}

/** Default Canvas2D palette, matching DEFAULT_APPEARANCE in src/ui/settings.ts. */
export const DEFAULT_CHART_THEME: ChartTheme = chartThemeFromColors({
  background: '#0b0f14',
  panel: '#111821',
  up: '#34d399',
  down: '#fb7185',
  grid: '#1a2431',
  crosshair: '#7b8ea5',
  text: '#e8eef5',
});

/** Backwards-compatible alias for existing chart exports. */
export const THEME = DEFAULT_CHART_THEME;
