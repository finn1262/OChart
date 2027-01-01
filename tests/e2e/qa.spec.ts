import { _electron as electron, expect, test } from '@playwright/test';

test('running app enforces renderer sandbox and O-Chart identity', async () => {
  const electronApp = await electron.launch({ args: ['.', '--disable-gpu'] });
  try {
    const page = await electronApp.firstWindow();
    await page.waitForLoadState('domcontentloaded');
    await expect(page).toHaveTitle('O-Chart');

    const env = await page.evaluate(async () => {
      let networkBlocked = false;
      try {
        await fetch('https://data-api.binance.vision/api/v3/time');
      } catch {
        networkBlocked = true;
      }
      return {
        bridge: typeof window.ochart,
        bridgeFrozen: Object.isFrozen(window.ochart),
        nodeRequire: typeof (globalThis as { require?: unknown }).require,
        nodeProcess: typeof (globalThis as { process?: unknown }).process,
        theme: getComputedStyle(document.documentElement).colorScheme,
        background: getComputedStyle(document.body).backgroundColor,
        networkBlocked,
        titleText: document.body.innerText,
      };
    });

    expect(env.bridge).toBe('object');
    expect(env.bridgeFrozen).toBe(true);
    expect(env.nodeRequire).toBe('undefined');
    expect(env.nodeProcess).toBe('undefined');
    expect(env.theme).toBe('dark');
    expect(env.networkBlocked).toBe(true);
    expect(env.titleText).toContain('O-Chart');
  } finally {
    await electronApp.close();
  }
});