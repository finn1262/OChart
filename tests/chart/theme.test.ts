import { describe, expect, it } from 'vitest';
import { chartThemeFromColors, DEFAULT_CHART_THEME } from '../../src/chart/theme.js';
import { DEFAULT_APPEARANCE } from '../../src/ui/settings.js';

describe('shared chart/appearance theme (#224)', () => {
  it('derives default Canvas2D colours from DEFAULT_APPEARANCE', () => {
    expect(DEFAULT_CHART_THEME).toMatchObject({
      background: DEFAULT_APPEARANCE.background,
      panel: DEFAULT_APPEARANCE.panel,
      grid: DEFAULT_APPEARANCE.grid,
      crosshair: DEFAULT_APPEARANCE.crosshair,
      up: DEFAULT_APPEARANCE.up,
      down: DEFAULT_APPEARANCE.down,
      text: DEFAULT_APPEARANCE.text,
    });
  });

  it('derives volume alpha and crosshair sync colours from up/down/crosshair', () => {
    const theme = chartThemeFromColors({
      background: '#123456', panel: '#111821', up: '#00ff00', down: '#ff0000',
      grid: '#1a2431', crosshair: '#808080', text: '#e8eef5',
    });
    expect(theme.background).toBe('#123456');
    expect(theme.volumeUp).toBe('rgba(0, 255, 0, 0.38)');
    expect(theme.volumeDown).toBe('rgba(255, 0, 0, 0.38)');
    expect(theme.crosshairSync).toBe('rgba(128, 128, 128, 0.75)');
  });
});
