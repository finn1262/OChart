import { describe, expect, it } from 'vitest';
import { DEFAULT_APPEARANCE, appearanceToCssVars, validateAppearance } from '../../src/ui/settings.js';

describe('magnet mode appearance persistence', () => {
  it('validates and preserves explicit off/weak/strong magnet modes', () => {
    for (const mode of ['off', 'weak', 'strong'] as const) {
      const parsed = validateAppearance({ ...DEFAULT_APPEARANCE, magnetMode: mode });
      expect(parsed?.magnetMode).toBe(mode);
      expect(appearanceToCssVars(parsed!)['--magnet-mode']).toBe(mode);
    }
    expect(validateAppearance({ ...DEFAULT_APPEARANCE, magnetMode: 'invalid' })).toBeNull();
    expect(appearanceToCssVars(DEFAULT_APPEARANCE)['--magnet-mode']).toBe('off');
  });
});