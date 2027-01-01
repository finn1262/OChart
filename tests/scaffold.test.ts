import { describe, expect, it } from 'vitest';
import { CSP, WEB_PREFERENCES, validateOutboundUrl, sanitizeRelativePath } from '../src/main/security.js';

describe('Electron security baseline', () => {
  it('enforces contextIsolation, sandbox and disabled nodeIntegration', () => {
    expect(WEB_PREFERENCES.contextIsolation).toBe(true);
    expect(WEB_PREFERENCES.sandbox).toBe(true);
    expect(WEB_PREFERENCES.nodeIntegration).toBe(false);
    expect(WEB_PREFERENCES.webSecurity).toBe(true);
  });

  it('blocks renderer network access via CSP', () => {
    expect(CSP).toContain("connect-src 'self' ochart:");
    expect(CSP).toContain("worker-src 'self'");
  });

  it('allows only venued https/wss hosts', () => {
    expect(validateOutboundUrl('https://data-api.binance.vision/api/v3/klines', 'https').hostname)
      .toBe('data-api.binance.vision');
    expect(() => validateOutboundUrl('https://evil.example/steal', 'https')).toThrow(/allowlist/);
    expect(() => validateOutboundUrl('http://data-api.binance.vision/', 'https')).toThrow(/https/);
    expect(() => validateOutboundUrl('wss://evil.example/', 'wss')).toThrow(/allowlist/);
    expect(() => validateOutboundUrl('https://user:pass@data-api.binance.vision/', 'https')).toThrow(/Credentials/);
  });

  it('sanitizes workspace relative paths', () => {
    expect(sanitizeRelativePath('exports/bars.csv')).toBe('exports/bars.csv');
    expect(() => sanitizeRelativePath('../../secrets')).toThrow();
    expect(() => sanitizeRelativePath('C:\\Windows\\win.ini')).toThrow();
  });
});