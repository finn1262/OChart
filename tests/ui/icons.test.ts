import { describe, expect, it } from 'vitest';
import { icon } from '../../src/ui/icons.js';
import { DRAWING_TOOLS } from '../../src/ui/drawing-rail.js';

describe('inline SVG icon set', () => {
  it('renders original inline SVGs with no external asset references', () => {
    const svg = icon('brand');
    expect(svg).toContain('<svg ');
    expect(svg).toContain('viewBox="0 0 24 24"');
    expect(svg).not.toMatch(/url\(\s*['"]?https?:/);
    expect(svg).not.toMatch(/\shref=/);
    expect(svg).not.toContain('<image');
  });

  it('covers every drawing rail tool', () => {
    const names = new Set(DRAWING_TOOLS.map((tool) => tool.iconName));
    expect(names.size).toBe(DRAWING_TOOLS.length);
  });
});
