import { expect, test, type Page } from '@playwright/test';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { launchOChart, makeTempUserDataDir } from './launch.js';

interface QaDialogState {
  openPath: string;
  savePath: string;
}

async function waitReady(page: Page): Promise<void> {
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('.ochart-pane-canvas').first().waitFor();
}

async function cssVar(page: Page, name: string): Promise<string> {
  return page.evaluate((variable) => getComputedStyle(document.querySelector('.ochart-shell') as Element).getPropertyValue(variable).trim(), name);
}

test('workspace, layout, panels and settings persist across a full app restart', async () => {
  test.setTimeout(90_000);
  const userDataDir = makeTempUserDataDir('ochart-e2e-persist-');
  try {
    const first = await launchOChart({ userDataDir, cleanup: false, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      const page = first.page;
      await waitReady(page);
      // Layout: 2 charts vertical
      await page.locator('button[title="Layouts"]').click();
      await page.locator('.ochart-layout-menu button[title^="2 charts"]').first().click();
      await expect(page.locator('.ochart-pane')).toHaveCount(2);
      await expect(page.locator('.ochart-splitter')).toHaveCount(1);
      // Panels: right collapsed, bottom expanded
      await page.keyboard.press('Alt+1');
      await expect(page.locator('.ochart-right-panel')).toBeHidden();
      await page.keyboard.press('Alt+2');
      await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
      // Chart style Line and interval 5m
      await page.locator('button[title="Chart style"]').click();
      await page.locator('.ochart-popover button[title="Line"]').click();
      await expect(page.locator('button[title="Chart style"]')).toContainText('Line');
      await page.locator('button[title="Change interval"]').click();
      await page.locator('.ochart-popover button[title="Set interval 5m"]').click();
      await expect(page.locator('button[title="Change interval"]')).toContainText('5m');
      // Settings: colors, grid off, log scale, magnet strong
      await page.keyboard.press('Control+,');
      await page.getByLabel('Chart background').fill('#123456');
      await page.getByLabel('Rising bars').fill('#00ff88');
      await page.getByLabel('Show chart grid').uncheck();
      await page.getByLabel('Price scale mode').selectOption('log');
      await page.getByLabel('Magnet mode').selectOption('strong');
      await page.locator('button[title="Apply settings"]').click();
      await expect.poll(() => cssVar(page, '--bg')).toBe('#123456');
      await expect.poll(() => cssVar(page, '--up')).toBe('#00ff88');
      await expect.poll(() => cssVar(page, '--grid-visible')).toBe('0');
      // Wait until debounced workspace save and appearance file have reached disk.
      await expect.poll(async () => page.evaluate(async () => {
        const doc = await window.ochart.loadWorkspace();
        return doc ? {
          kind: doc.layouts[0]?.kind,
          chartType: doc.layouts[0]?.panes[0]?.chartType,
          timeframe: doc.layouts[0]?.panes[0]?.timeframe.id,
          right: doc.preferences.showRightPanel,
          bottom: doc.preferences.showBottomPanel,
        } : null;
      }), { timeout: 8000 }).toEqual({ kind: '2-v', chartType: 'line', timeframe: '5m', right: false, bottom: true });
      await expect.poll(async () => page.evaluate(async () => {
        const raw = await window.ochart.readWorkspaceFile('appearance.json');
        const a = JSON.parse(raw) as { background?: string; up?: string; showGrid?: boolean; scaleMode?: string; magnetMode?: string };
        return { background: a.background, up: a.up, showGrid: a.showGrid, scaleMode: a.scaleMode, magnetMode: a.magnetMode };
      }), { timeout: 8000 }).toEqual({
        background: '#123456', up: '#00ff88', showGrid: false, scaleMode: 'log', magnetMode: 'strong',
      });
    } finally {
      await first.app.close();
    }

    const second = await launchOChart({ userDataDir, env: { OCHART_LATENCY_TEST: '1' } });
    try {
      const page = second.page;
      await waitReady(page);
      await expect(page.locator('.ochart-pane')).toHaveCount(2);
      await expect(page.locator('.ochart-splitter')).toHaveCount(1);
      await expect(page.locator('.ochart-right-panel')).toBeHidden();
      await expect(page.locator('.ochart-bottom-panel')).toBeVisible();
      await expect(page.locator('button[title="Chart style"]')).toContainText('Line');
      await expect(page.locator('button[title="Change interval"]')).toContainText('5m');
      await expect.poll(() => cssVar(page, '--bg')).toBe('#123456');
      await expect.poll(() => cssVar(page, '--up')).toBe('#00ff88');
      await expect.poll(() => cssVar(page, '--grid-visible')).toBe('0');
      await expect(page.locator('[data-magnet-mode]').first()).toHaveAttribute('data-magnet-mode', 'strong');
      await page.keyboard.press('Control+,');
      await expect(page.getByLabel('Chart background')).toHaveValue('#123456');
      await expect(page.getByLabel('Show chart grid')).not.toBeChecked();
      await expect(page.getByLabel('Price scale mode')).toHaveValue('log');
      await expect(page.getByLabel('Magnet mode')).toHaveValue('strong');
      // Reset to defaults restores colors/grid immediately.
      await page.locator('button[title="Reset to defaults"]').click();
      await expect.poll(() => cssVar(page, '--bg')).toBe('#0b0f14');
      await expect.poll(() => cssVar(page, '--up')).toBe('#34d399');
      await expect.poll(() => cssVar(page, '--grid-visible')).toBe('1');
    } finally {
      await second.app.close();
    }
  } finally {
    rmSync(userDataDir, { recursive: true, force: true });
  }
});

test('clean profile shows zero quarantine warnings across repeated launches', async () => {
  test.setTimeout(60_000);
  const userDataDir = makeTempUserDataDir('ochart-e2e-clean-');
  try {
    for (let launchIndex = 0; launchIndex < 3; launchIndex++) {
      const launched = await launchOChart({
        userDataDir,
        cleanup: launchIndex === 2,
        env: { OCHART_LATENCY_TEST: '1' },
      });
      const pageErrors: string[] = [];
      launched.page.on('pageerror', (error) => pageErrors.push(error.message));
      try {
        await waitReady(launched.page);
        expect(await launched.page.evaluate(() => window.ochart.workspaceStatus())).toEqual({ warnings: [] });
        await expect(launched.page.locator('.ochart-quarantine-warning')).toBeHidden();
        expect(pageErrors).toEqual([]);
      } finally {
        await launched.app.close();
      }
    }
  } finally {
    rmSync(userDataDir, { recursive: true, force: true });
  }
});

test('CSV/JSON bar export/import and workspace export/import round-trip through dialogs', async () => {
  test.setTimeout(90_000);
  const ioDir = mkdtempSync(path.join(tmpdir(), 'ochart-e2e-io-'));
  const userDataDir = makeTempUserDataDir('ochart-e2e-io-profile-');
  const launched = await launchOChart({ userDataDir, env: { OCHART_LATENCY_TEST: '1' } });
  const { app, page } = launched;
  const setOpen = (filePath: string) => app.evaluate((_electron, p) => {
    (globalThis as unknown as { __qaDialog: QaDialogState }).__qaDialog.openPath = p;
  }, filePath);
  const setSave = (filePath: string) => app.evaluate((_electron, p) => {
    (globalThis as unknown as { __qaDialog: QaDialogState }).__qaDialog.savePath = p;
  }, filePath);
  try {
    await waitReady(page);
    // Stub native file dialogs in main; main still enforces one-shot dialog path grants.
    await app.evaluate(({ dialog }) => {
      (globalThis as unknown as { __qaDialog: QaDialogState }).__qaDialog = { openPath: '', savePath: '' };
      dialog.showOpenDialog = async () => ({
        canceled: false,
        filePaths: [(globalThis as unknown as { __qaDialog: QaDialogState }).__qaDialog.openPath],
      });
      dialog.showSaveDialog = async () => ({
        canceled: false,
        filePath: (globalThis as unknown as { __qaDialog: QaDialogState }).__qaDialog.savePath,
      });
    });
    const openPanel = async (): Promise<void> => {
      await page.locator('button[title="More tools"]').click();
      await page.locator('button[title="Import / export CSV, JSON and workspace"]').click();
      await expect(page.locator('.ochart-dialog-title')).toHaveText('Import / export');
    };
    const dialog = page.locator('.ochart-dialog');
    await openPanel();

    // Export bars CSV
    const csvPath = path.join(ioDir, 'bars.csv');
    await setSave(csvPath);
    await dialog.getByRole('button', { name: 'Export bars CSV' }).click();
    await expect(dialog).toContainText(`Exported bars to ${csvPath}`);
    await expect.poll(() => existsSync(csvPath)).toBe(true);
    const csvLines = readFileSync(csvPath, 'utf8').trim().split(/\r?\n/);
    expect(csvLines[0]).toBe('time,open,high,low,close,volume');
    expect(csvLines.length).toBeGreaterThan(50);

    // Export bars JSON
    const jsonPath = path.join(ioDir, 'bars.json');
    await setSave(jsonPath);
    await dialog.getByRole('button', { name: 'Export bars JSON' }).click();
    await expect(dialog).toContainText(`Exported bars to ${jsonPath}`);
    await expect.poll(() => existsSync(jsonPath)).toBe(true);
    const exported = JSON.parse(readFileSync(jsonPath, 'utf8')) as { version: number; bars: Array<Record<string, unknown>> };
    expect(exported.version).toBe(1);
    expect(exported.bars.length).toBe(csvLines.length - 1);
    expect(Object.keys(exported.bars[0] ?? {})).toEqual(expect.arrayContaining(['time', 'open', 'high', 'low', 'close', 'volume']));

    // Import 3 JSON bars and verify the active chart now exports exactly 3 bars.
    const import3 = path.join(ioDir, 'import3.json');
    writeFileSync(import3, JSON.stringify({ version: 1, bars: exported.bars.slice(0, 3) }));
    await setOpen(import3);
    await dialog.getByRole('button', { name: 'Import CSV / JSON bars' }).click();
    await expect(dialog).toContainText('Imported 3 bars, quarantined 0');
    const after3 = path.join(ioDir, 'after3.csv');
    await setSave(after3);
    await dialog.getByRole('button', { name: 'Export bars CSV' }).click();
    await expect(dialog).toContainText(`Exported bars to ${after3}`);
    await expect.poll(() => existsSync(after3)).toBe(true);
    expect(readFileSync(after3, 'utf8').trim().split(/\r?\n/)).toHaveLength(4);

    // Import 5 CSV bars back.
    const import5 = path.join(ioDir, 'import5.csv');
    writeFileSync(import5, csvLines.slice(0, 6).join('\n') + '\n');
    await setOpen(import5);
    await dialog.getByRole('button', { name: 'Import CSV / JSON bars' }).click();
    await expect(dialog).toContainText('Imported 5 bars, quarantined 0');
    const after5 = path.join(ioDir, 'after5.csv');
    await setSave(after5);
    await dialog.getByRole('button', { name: 'Export bars CSV' }).click();
    await expect(dialog).toContainText(`Exported bars to ${after5}`);
    await expect.poll(() => existsSync(after5)).toBe(true);
    expect(readFileSync(after5, 'utf8').trim().split(/\r?\n/)).toHaveLength(6);

    // Export workspace
    const wsPath = path.join(ioDir, 'workspace.json');
    await setSave(wsPath);
    await dialog.getByRole('button', { name: 'Export workspace' }).click();
    await expect(dialog).toContainText(`Exported workspace to ${wsPath}`);
    await expect.poll(() => existsSync(wsPath)).toBe(true);
    const exportedWs = JSON.parse(readFileSync(wsPath, 'utf8')) as {
      format: string; version: number; document: { activeLayoutId: string; layouts: Array<{ id: string; panes: Array<Record<string, unknown>> }>; watchlists: unknown[] };
    };
    expect(exportedWs.format).toBe('ochart-workspace');
    expect(exportedWs.version).toBe(1);
    expect(exportedWs.document.layouts[0]?.panes).toHaveLength(1);
    expect(exportedWs.document.watchlists.length).toBeGreaterThan(0);

    // Import a modified workspace (ETHUSDT 5m) and verify it applies.
    const importedDoc = structuredClone(exportedWs.document);
    const importedLayout = importedDoc.layouts[0];
    expect(importedLayout).toBeDefined();
    if (importedLayout) {
      importedLayout.id = 'layout-imported-qa';
      importedDoc.activeLayoutId = 'layout-imported-qa';
      importedLayout.panes[0] = {
        ...importedLayout.panes[0],
        symbol: { symbol: 'ETHUSDT', description: 'Ethereum / Tether', venue: 'BINANCE', market: 'spot', tickSize: 0.01 },
        timeframe: { id: '5m', value: 5, unit: 'minutes' },
      };
    }
    const importWs = path.join(ioDir, 'import-workspace.json');
    writeFileSync(importWs, JSON.stringify({ format: 'ochart-workspace', version: 1, document: importedDoc }));
    await setOpen(importWs);
    await dialog.getByRole('button', { name: 'Import workspace' }).click();
    await expect(dialog).toContainText('Workspace imported');
    await expect(page.locator('.ochart-pane-title').first()).toContainText('ETHUSDT');
    await expect(page.locator('.ochart-pane-title').first()).toContainText('5m');

    // Corrupt workspace import is quarantined and leaves the current workspace untouched.
    const badWs = path.join(ioDir, 'bad-workspace.json');
    writeFileSync(badWs, '{bad');
    await setOpen(badWs);
    await dialog.getByRole('button', { name: 'Import workspace' }).click();
    await expect(dialog).toContainText('Workspace quarantined');
    await expect(page.locator('.ochart-pane-title').first()).toContainText('ETHUSDT');
    await expect(page.locator('.ochart-pane-title').first()).toContainText('5m');
  } finally {
    await app.close();
    rmSync(ioDir, { recursive: true, force: true });
    rmSync(userDataDir, { recursive: true, force: true });
  }
});