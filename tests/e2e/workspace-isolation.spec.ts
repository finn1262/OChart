import { expect, test } from '@playwright/test';
import { existsSync, mkdirSync, readdirSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { launchOChart, makeTempUserDataDir } from './launch.js';

function snapshotDir(dir: string): Array<{ path: string; size: number; mtimeMs: number }> | null {
  if (!existsSync(dir)) return null;
  const entries: Array<{ path: string; size: number; mtimeMs: number }> = [];
  const walk = (current: string): void => {
    for (const entry of readdirSync(current, { withFileTypes: true })) {
      const full = path.join(current, entry.name);
      let stat;
      try {
        stat = statSync(full);
      } catch {
        continue;
      }
      if (entry.isDirectory()) {
        walk(full);
      } else if (entry.isFile()) {
        entries.push({ path: path.relative(dir, full), size: stat.size, mtimeMs: stat.mtimeMs });
      }
    }
  };
  walk(dir);
  entries.sort((a, b) => a.path.localeCompare(b.path));
  return entries;
}

const realProfileDir = path.join(process.env.APPDATA ?? path.join(process.env.USERPROFILE ?? '', 'AppData', 'Roaming'), 'O-Chart');

test('E2E launches use isolated temp userData and leave the real profile untouched', async () => {
  const before = snapshotDir(realProfileDir);
  const { app, page, userDataDir } = await launchOChart({ env: { OCHART_LATENCY_TEST: '1' } });
  try {
    expect(path.resolve(userDataDir).toLowerCase()).not.toBe(path.resolve(realProfileDir).toLowerCase());
    expect(userDataDir.toLowerCase().startsWith(path.resolve(tmpdir()).toLowerCase())).toBe(true);
    await page.waitForFunction(() => typeof window.ochart === 'object');
    await page.locator('.ochart-pane-canvas').first().waitFor();
    await page.evaluate(() => window.ochart.writeWorkspaceFile('workspace.json', '{corrupt'));
    await page.reload();
    const warning = page.locator('.ochart-quarantine-warning');
    await expect(warning).toBeVisible();
    await expect(warning).toContainText(/quarantined/i);
    await expect(warning).toHaveAttribute('role', 'alert');
    const workspaceDir = path.join(userDataDir, 'workspace');
    const files = readdirSync(workspaceDir);
    expect(files.some((name) => name.startsWith('workspace.corrupt.') && name.endsWith('.json'))).toBe(true);
    expect(files.includes('workspace.json')).toBe(false);
    expect(snapshotDir(realProfileDir)).toEqual(before);
  } finally {
    await app.close();
  }
  expect(existsSync(userDataDir)).toBe(false);
  expect(snapshotDir(realProfileDir)).toEqual(before);
});

test('historical quarantine files do not nag on later launches and stale temp files are cleaned', async () => {
  const userDataDir = makeTempUserDataDir('ochart-e2e-reuse-');
  const workspaceDir = path.join(userDataDir, 'workspace');
  mkdirSync(workspaceDir, { recursive: true });
  writeFileSync(path.join(workspaceDir, 'workspace.corrupt.1700000000000.json'), '{corrupt');
  const staleTemp = path.join(workspaceDir, 'workspace.json.1234.1700000000000.1.tmp');
  writeFileSync(staleTemp, '{partial');
  const past = new Date(Date.now() - 60 * 60_000);
  utimesSync(staleTemp, past, past);
  const freshTemp = path.join(workspaceDir, 'appearance.json.1234.1700000000001.2.tmp');
  writeFileSync(freshTemp, '{}');
  try {
    const first = await launchOChart({ userDataDir, cleanup: false, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      await first.page.waitForFunction(() => typeof window.ochart === 'object');
      await first.page.locator('.ochart-pane-canvas').first().waitFor();
      expect(await first.page.evaluate(() => window.ochart.workspaceStatus())).toEqual({ warnings: [] });
      await expect(first.page.locator('.ochart-quarantine-warning')).toBeHidden();
      expect(existsSync(staleTemp)).toBe(false);
      expect(existsSync(freshTemp)).toBe(true);
      const archiveDir = path.join(workspaceDir, 'quarantine-archive');
      expect(readdirSync(archiveDir)).toContain('workspace.corrupt.1700000000000.json');

      // Fresh corruption in this session is surfaced with role=alert.
      await first.page.evaluate(() => window.ochart.writeWorkspaceFile('workspace.json', '{corrupt'));
      await first.page.reload();
      const warning = first.page.locator('.ochart-quarantine-warning');
      await expect(warning).toBeVisible();
      await expect(warning).toHaveAttribute('role', 'alert');
      await expect(warning).toContainText(/quarantined/i);
      await warning.getByRole('button', { name: 'Dismiss' }).click();
      await expect(warning).toBeHidden();

      // A later fresh corruption re-raises the alert even after an earlier dismissal.
      await first.page.evaluate(() => window.ochart.writeWorkspaceFile('workspace.json', '{corrupt'));
      await first.page.reload();
      await expect(warning).toBeVisible();
      await expect(warning).toContainText(/quarantined/i);
      expect(readdirSync(workspaceDir).some((name) => name.startsWith('workspace.corrupt.'))).toBe(true);
    } finally {
      await first.app.close();
    }

    // Second launch against the same profile: previous quarantine archived, corrupt active file
    // was removed, and no warning is shown for already-recovered history.
    const second = await launchOChart({ userDataDir, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      await second.page.waitForFunction(() => typeof window.ochart === 'object');
      await second.page.locator('.ochart-pane-canvas').first().waitFor();
      expect(await second.page.evaluate(() => window.ochart.workspaceStatus())).toEqual({ warnings: [] });
      await expect(second.page.locator('.ochart-quarantine-warning')).toBeHidden();
      const archived = readdirSync(path.join(workspaceDir, 'quarantine-archive'))
        .filter((name) => name.startsWith('workspace.corrupt.'));
      expect(archived.length).toBeGreaterThanOrEqual(3);
      expect(existsSync(path.join(workspaceDir, 'workspace.json'))).toBe(false);
    } finally {
      await second.app.close();
    }
  } finally {
    rmSync(userDataDir, { recursive: true, force: true });
  }
});

test('closing the window flushes a pending debounced workspace save', async () => {
  const userDataDir = makeTempUserDataDir('ochart-e2e-close-');
  try {
    const first = await launchOChart({ userDataDir, cleanup: false, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      await first.page.waitForFunction(() => typeof window.ochart === 'object');
      await first.page.locator('.ochart-pane-canvas').first().waitFor();
      // Toggle the right panel (debounced save) and close immediately, before the 300 ms timer fires.
      await first.page.keyboard.press('Alt+1');
      await expect(first.page.locator('.ochart-right-panel')).toBeHidden();
      expect(existsSync(path.join(userDataDir, 'workspace', 'workspace.json'))).toBe(false);
    } finally {
      await first.app.close();
    }
    const second = await launchOChart({ userDataDir, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      await second.page.waitForFunction(() => typeof window.ochart === 'object');
      await second.page.locator('.ochart-pane-canvas').first().waitFor();
      const saved = await second.page.evaluate(() => window.ochart.loadWorkspace());
      expect(saved?.preferences.showRightPanel).toBe(false);
      await expect(second.page.locator('.ochart-quarantine-warning')).toBeHidden();
    } finally {
      await second.app.close();
    }
  } finally {
    rmSync(userDataDir, { recursive: true, force: true });
  }
});
