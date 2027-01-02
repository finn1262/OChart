import type { ElectronApplication, Page } from '@playwright/test';
import type { LatencyStats } from '../../src/shared/contracts.js';
import { launchOChart } from './launch.js';

/** Launches the built Electron app with the env-gated deterministic mock bridge enabled. */
export async function launchLatencyApp(): Promise<{ app: ElectronApplication; page: Page }> {
  const { app, page } = await launchOChart({ env: { OCHART_LATENCY_TEST: '1' } });
  await page.waitForFunction(() => typeof window.ochart === 'object' && typeof window.ochartLatencyTest === 'object');
  await page.locator('canvas').first().waitFor();
  return { app, page };
}

/** Launches the built Electron app in normal (non-test) mode with OCHART_LATENCY_TEST explicitly unset. */
export async function launchDefaultApp(): Promise<{ app: ElectronApplication; page: Page }> {
  const { app, page } = await launchOChart({ env: { OCHART_LATENCY_TEST: undefined } });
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
