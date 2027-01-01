import { _electron as electron, type ElectronApplication, type Page } from '@playwright/test';
import type { LatencyStats } from '../../src/shared/contracts.js';

/** Launches the built Electron app with the env-gated deterministic mock bridge enabled. */
export async function launchLatencyApp(): Promise<{ app: ElectronApplication; page: Page }> {
  const exe = process.env.OCHART_E2E_EXE;
  const env = { ...process.env };
  delete env.OCHART_LATENCY_TEST;
  env.OCHART_LATENCY_TEST = '1';
  const app = await electron.launch(exe
    ? { executablePath: exe, args: ['--disable-gpu'], env }
    : { args: ['.', '--disable-gpu'], env });
  const page = await app.firstWindow();
  await page.waitForLoadState('domcontentloaded');
  await page.waitForFunction(() => typeof window.ochart === 'object' && typeof window.ochartLatencyTest === 'object');
  await page.locator('canvas').first().waitFor();
  return { app, page };
}

/** Launches the built Electron app in normal (non-test) mode with OCHART_LATENCY_TEST explicitly unset. */
export async function launchDefaultApp(): Promise<{ app: ElectronApplication; page: Page }> {
  const env = { ...process.env };
  delete env.OCHART_LATENCY_TEST;
  const app = await electron.launch({ args: ['.', '--disable-gpu'], env });
  const page = await app.firstWindow();
  await page.waitForLoadState('domcontentloaded');
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('canvas').first().waitFor();
  return { app, page };
}

/** Formats a latency snapshot for CI logs; never includes payloads or secrets. */
export function formatLatencyStats(stats: LatencyStats): string {
  const p = stats.messageToScreen;
  return [
    `samples=${p.count}`,
    `bars=${stats.lastBarCount ?? 'n/a'}`,
    `p50=${p.p50?.toFixed(2) ?? 'n/a'}ms`,
    `p95=${p.p95?.toFixed(2) ?? 'n/a'}ms`,
    `p99=${p.p99?.toFixed(2) ?? 'n/a'}ms`,
    `max=${p.max?.toFixed(2) ?? 'n/a'}ms`,
    `dropped=${stats.droppedSamples}`,
    `exchangeToScreen=${stats.exchangeToScreen.available ? 'available' : 'unavailable'}`,
  ].join(' ');
}
