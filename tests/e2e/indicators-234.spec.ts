import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { _electron as electron, expect, test, type ElectronApplication, type Page } from '@playwright/test';

test.setTimeout(180_000);

interface IsolatedApp {
  app: ElectronApplication;
  readonly page: Page;
  readonly userDataDir: string;
  close(): Promise<void>;
}

/**
 * Launches the built app with a unique temporary --user-data-dir so the real
 * %APPDATA%/O-Chart workspace is never read or written by this spec (#232, #234).
 */
async function launchOn(userDataDir: string): Promise<{ app: ElectronApplication; page: Page }> {
  const exe = process.env.OCHART_E2E_EXE;
  const env = { ...process.env };
  delete env.OCHART_LATENCY_TEST;
  const args = ['--disable-gpu', `--user-data-dir=${userDataDir}`];
  const app = await electron.launch(exe
    ? { executablePath: exe, args, env }
    : { args: ['.', ...args], env });
  const actual = await app.evaluate(({ app: electronApp }) => electronApp.getPath('userData'));
  if (path.resolve(actual) !== path.resolve(userDataDir)) {
    try { await app.close(); } catch { /* ignore */ }
    throw new Error(`User data isolation failed: app uses ${actual}, expected ${userDataDir}`);
  }
  const page = await app.firstWindow();
  await page.waitForLoadState('domcontentloaded');
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('canvas').first().waitFor();
  await page.locator('button[title="Indicators and scripts (/)"]').waitFor();
  return { app, page };
}

async function launchIsolated(): Promise<IsolatedApp> {
  const userDataDir = mkdtempSync(path.join(tmpdir(), 'ochart-234-'));
  const launched = await launchOn(userDataDir);
  const iso: IsolatedApp = {
    app: launched.app,
    page: launched.page,
    userDataDir,
    async close(): Promise<void> {
      try { await iso.app.close(); } catch { /* already closed */ }
      // Windows may hold Chromium profile locks briefly after exit.
      try { rmSync(userDataDir, { recursive: true, force: true, maxRetries: 15, retryDelay: 200 }); } catch { /* temp dir */ }
    },
  };
  return iso;
}

/** Reads indicator-prefs.json through the app bridge, returning null while corrupt/unreadable. */
async function readPrefs(page: Page): Promise<Record<string, unknown> | null> {
  try {
    const raw = await page.evaluate(() => window.ochart.readWorkspaceFile('indicator-prefs.json'));
    return JSON.parse(raw) as Record<string, unknown>;
  } catch {
    return null;
  }
}

async function openIndicators(page: Page): Promise<void> {
  await page.locator('button[title="Indicators and scripts (/)"]').click();
  await expect(page.locator('.ochart-dialog-title')).toHaveText('Indicators & scripts');
}

async function saveWorkspace(page: Page): Promise<void> {
  await page.keyboard.press('Control+s');
  await page.waitForTimeout(250);
}

async function addBuiltin(page: Page, query: string, edit?: (page: Page) => Promise<void>): Promise<void> {
  await openIndicators(page);
  const search = page.getByLabel('Filter indicators');
  await search.fill(query);
  await search.press('Enter');
  await expect(page.locator('.ochart-indicator-settings')).toBeVisible();
  if (edit) await edit(page);
  await page.locator('button[title="Add selected indicator to the active chart"]').click();
  await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
}

async function compileScript(
  page: Page,
  language: 'javascript' | 'typescript' | 'pine' | 'python',
  name: string,
  source: string,
): Promise<void> {
  await openIndicators(page);
  await page.getByRole('button', { name: 'Script editor', exact: true }).click();
  await page.getByLabel('Script name').fill(name);
  await page.getByLabel('Language').selectOption(language);
  await page.getByLabel('Script source').fill(source);
  await page.locator('button[title="Compile script and add to the chart"]').click();
}

async function activeRow(page: Page, text: string) {
  await openIndicators(page);
  await page.getByRole('button', { name: 'Active', exact: true }).click();
  return page.locator('.ochart-object-row[data-study-id]', { hasText: text }).first();
}

test('picker: search, categories, badges, keyboard add, edit inputs/styles and favorites persist across restart', async () => {
  const iso = await launchIsolated();
  const { page } = iso;
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  try {
    await openIndicators(page);
    const search = page.getByRole('searchbox', { name: 'Filter indicators' });
    await expect(search).toBeVisible();
    await expect(search).toBeFocused();
    const list = page.getByRole('list', { name: 'Indicators' });
    await expect(list).toBeVisible();
    // Rows mount once indicator-prefs.json has loaded; they never use the Active-tab row class.
    await expect(list.locator('.ochart-picker-row').first()).toBeVisible();
    expect(await list.locator('.ochart-object-row').count()).toBe(0);
    // Category headings in display order.
    const headings = await list.locator('.ochart-menu-title').allTextContents();
    expect(headings).toEqual(['Moving Averages', 'Volatility', 'Momentum', 'Trend', 'Volume']);
    // Every row carries an Overlay/Pane badge matching its declared placement.
    const overlayBadge = page.locator('.ochart-picker-row[data-plugin-id="keltner"]');
    await expect(overlayBadge).toContainText('Keltner Channels');
    await expect(overlayBadge).toContainText('Overlay');
    const paneBadge = page.locator('.ochart-picker-row[data-plugin-id="rsi"]');
    await expect(paneBadge).toContainText('Pane');
    // Arrow navigation moves the single is-active row and aria-current on the select button.
    const activePlugin = (): Promise<string | null> => page.locator('.ochart-picker-row.is-active').getAttribute('data-plugin-id');
    const firstActive = await activePlugin();
    expect(firstActive).toBe('ema');
    expect(await page.locator('.ochart-picker-row.is-active').count()).toBe(1);
    await search.press('ArrowDown');
    await expect.poll(activePlugin).not.toBe(firstActive);
    expect(await page.locator('.ochart-picker-row.is-active').count()).toBe(1);

    // Search narrows to one row and Enter reveals its editor.
    await search.fill('keltner');
    await expect(page.locator('.ochart-picker-list .ochart-picker-row')).toHaveCount(1);
    await expect(page.locator('.ochart-picker-row.is-active')).toHaveAttribute('data-plugin-id', 'keltner');
    await expect(page.locator('.ochart-picker-row.is-active .ochart-menu-row')).toHaveAttribute('aria-current', 'true');
    await search.press('Enter');
    await expect(page.locator('.ochart-indicator-settings')).toContainText('Keltner Channels');
    await page.getByLabel('Length', { exact: true }).fill('21');
    await page.getByLabel('Multiplier').fill('2.5');
    await page.getByLabel('Line width').fill('4');
    await page.getByLabel('Band color', { exact: true }).fill('#ff00aa');
    await page.locator('button[title="Add selected indicator to the active chart"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await saveWorkspace(page);
    const doc1 = await page.evaluate(() => window.ochart.loadWorkspace());
    const study1 = doc1?.layouts[0]?.panes[0]?.studies[0];
    expect(study1?.pluginId).toBe('keltner');
    expect(study1?.pane).toBe('overlay');
    expect(study1?.inputs).toMatchObject({ period: 21, multiplier: 2.5, atrPeriod: 10 });
    expect(study1?.styles).toEqual({ basis: '#f0b90b', band: '#ff00aa', lineWidth: '4' });

    // Cannot save an out-of-range width; validation error is visible.
    await openIndicators(page);
    await page.getByLabel('Filter indicators').fill('bollinger');
    await page.getByLabel('Filter indicators').press('Enter');
    await page.getByLabel('Line width').fill('9');
    await page.locator('button[title="Add selected indicator to the active chart"]').click();
    await expect(page.locator('.ochart-indicator-settings .ochart-form-error')).toContainText('whole number between 1 and 6');
    await page.locator('button[title="Close dialog"]').click();

    // Add a pane indicator through the keyboard and check pane routing in the saved workspace.
    await openIndicators(page);
    await page.getByLabel('Filter indicators').fill('adx');
    await page.getByLabel('Filter indicators').press('Enter');
    await page.locator('button[title="Add selected indicator to the active chart"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await saveWorkspace(page);

    // Favorite Keltner via its star; indicator-prefs.json is written to the workspace.
    await openIndicators(page);
    await page.getByLabel('Filter indicators').fill('keltner');
    const star = page.locator('button[title="Add Keltner Channels to favorites"]');
    await expect(star).toHaveAttribute('aria-pressed', 'false');
    await star.click();
    await expect(page.locator('button[title="Remove Keltner Channels from favorites"]')).toHaveAttribute('aria-pressed', 'true');
    await expect.poll(async () => (await readPrefs(page))?.['favorites']).toContain('keltner');
    const prefs = await readPrefs(page);
    expect(prefs?.['version']).toBe(1);
    expect(prefs?.['recent']).toEqual(expect.arrayContaining(['keltner', 'adx']));
    expect((prefs?.['recent'] as string[])[0]).toBe('adx');

    // Restart the app on the same isolated user data: favorites, recents and workspace survive.
    await iso.app.close();
    const restarted = await launchOn(iso.userDataDir);
    iso.app = restarted.app;
    const page2 = restarted.page;
    page2.on('pageerror', (error) => errors.push(error.message));

    const doc2 = await page2.evaluate(() => window.ochart.loadWorkspace());
    const studies2 = doc2?.layouts[0]?.panes[0]?.studies ?? [];
    expect(studies2.map((s) => s.pluginId)).toEqual(['keltner', 'adx']);
    expect(studies2[1]?.pane).toBe(1);

    await openIndicators(page2);
    const list2 = page2.getByRole('list', { name: 'Indicators' });
    await expect(list2.locator('.ochart-picker-row').first()).toBeVisible();
    const headings2 = await list2.locator('.ochart-menu-title').allTextContents();
    expect(headings2[0]).toBe('Favorites');
    expect(headings2[1]).toBe('Recent');
    const firstSection = list2.locator('.ochart-picker-row').first();
    await expect(firstSection).toHaveAttribute('data-plugin-id', 'keltner');
    await expect(page2.locator('button[title="Remove Keltner Channels from favorites"]')).toHaveAttribute('aria-pressed', 'true');
    // Unfavoriting removes the Favorites group and updates the persisted file.
    await page2.locator('button[title="Remove Keltner Channels from favorites"]').click();
    await expect.poll(async () => (await readPrefs(page2))?.['favorites']).toEqual([]);
    expect(errors).toEqual([]);
  } finally {
    await iso.close();
  }
});

test('active studies: edit settings, hide/show, remove and corrupt prefs recovery', async () => {
  const iso = await launchIsolated();
  const { page } = iso;
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  try {
    await addBuiltin(page, 'rsi', async (p) => {
      await p.getByLabel('Length', { exact: true }).fill('7');
      await p.getByLabel('Line color', { exact: true }).fill('#00ffcc');
      await p.getByLabel('Line width').fill('3');
    });
    await saveWorkspace(page);
    let study = (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies[0];
    expect(study?.pluginId).toBe('rsi');
    expect(study?.pane).toBe(1);
    expect(study?.inputs.period).toBe(7);
    expect(study?.styles).toEqual({ line: '#00ffcc', lineWidth: '3' });

    const row = await activeRow(page, 'rsi');
    await expect(row).toContainText('Relative Strength Index');
    await expect(row).toContainText('Pane');
    await row.locator('button[title="Edit indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-title')).toHaveText('Relative Strength Index settings');
    await page.getByLabel('Length', { exact: true }).fill('9');
    await page.getByLabel('Line color', { exact: true }).fill('#ff00aa');
    await page.locator('button[title="Save indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await saveWorkspace(page);
    study = (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies[0];
    expect(study?.inputs.period).toBe(9);
    expect(study?.styles).toEqual({ line: '#ff00aa', lineWidth: '3' });

    // Toggle visibility and verify the icon flips; then remove the study.
    const row2 = await activeRow(page, 'rsi');
    await row2.locator('button[title="Hide study"]').click();
    await expect(row2.locator('button[title="Show study"]')).toBeVisible();
    await row2.locator('button[title="Show study"]').click();
    await expect(row2.locator('button[title="Hide study"]')).toBeVisible();
    await row2.locator('button[title="Remove study"]').click();
    await expect(page.locator('.ochart-object-row[data-study-id]')).toHaveCount(0);
    await expect(page.locator('.ochart-tab-panel:not([hidden]) .ochart-empty')).toContainText('No active studies');
    await page.locator('button[title="Close dialog"]').click();
    await saveWorkspace(page);
    expect((await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies).toEqual([]);

    // Corrupt indicator-prefs.json must not break the picker; toggling a favorite rewrites a valid file.
    await page.evaluate(() => window.ochart.writeWorkspaceFile('indicator-prefs.json', '{not valid json'));
    await page.reload();
    await page.waitForFunction(() => typeof window.ochart === 'object');
    await page.locator('canvas').first().waitFor();
    await openIndicators(page);
    await expect(page.locator('.ochart-picker-list .ochart-picker-row')).toHaveCount(24);
    await page.getByLabel('Filter indicators').fill('sma');
    await page.locator('button[title="Add Simple Moving Average to favorites"]').click();
    // The star must flip before the persisted file is polled, so a lost click cannot hide behind the poll.
    const removeStar = page.locator('button[title="Remove Simple Moving Average from favorites"]');
    await expect(removeStar).toHaveAttribute('aria-pressed', 'true');
    await expect(removeStar).toContainText('★');
    await expect.poll(async () => (await readPrefs(page))?.['favorites']).toEqual(['sma']);
    expect(errors).toEqual([]);
  } finally {
    await iso.close();
  }
});

test('custom scripts: JS/TS/Pine/Python compile, edit, persist across reload, pane routing and errors', async () => {
  const iso = await launchIsolated();
  const { page } = iso;
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const jsSource = [
    "defineStudy({ name: 'E2E JS Range', pane: 'pane', inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 3, min: 1, max: 50 }], styles: [{ key: 'line', label: 'Line color', default: '#4f9cff' }] });",
    "plot('Range', bars.map((b, i) => { let hi = -Infinity, lo = Infinity; for (let j = Math.max(0, i - inputs.period + 1); j <= i; j++) { hi = Math.max(hi, bars[j].high); lo = Math.min(lo, bars[j].low); } return hi - lo; }), { color: styles.line, kind: 'line' });",
  ].join('\n');
  const tsSource = [
    "defineStudy({ name: 'E2E TS Delta', pane: 'overlay', inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 4, min: 1, max: 50 }], styles: [{ key: 'line', label: 'Line color', default: '#f0b90b' }] });",
    'const period: number = inputs.period;',
    'const values: number[] = [];',
    'for (let i = 0; i < bars.length; i++) {',
    '  if (i < period) { values.push(0); } else { values.push((bars[i].close - bars[i - period].close) * 1); }',
    '}',
    "plot('Delta', values, { color: styles.line, kind: 'line' });",
  ].join('\n');
  const pineSource = [
    '//@version=5',
    'indicator("E2E Pine SMA", overlay=true)',
    'len = input.int(5, "Length", minval=1, maxval=50)',
    'plot(ta.sma(close, len), "SMA", color=color.teal)',
  ].join('\n');
  const pythonSource = [
    "STUDY = {'name': 'E2E Python SMA', 'pane': 'pane', 'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3, 'min': 1, 'max': 50}], 'styles': [{'key': 'line', 'label': 'Line color', 'default': '#26a69a'}]}",
    'def compute(bars, inputs):',
    "    period = int(inputs['period'])",
    '    values = []',
    '    for i, bar in enumerate(bars):',
    '        if i < period - 1:',
    '            values.append(None)',
    '        else:',
    '            values.append(sum(b["close"] for b in bars[i - period + 1:i + 1]) / period)',
    "    ochart_plot('SMA', values, {'color': styles['line'], 'kind': 'line'})",
  ].join('\n');
  try {
    await compileScript(page, 'javascript', 'E2E JS Range', jsSource);
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0, { timeout: 15_000 });
    await compileScript(page, 'typescript', 'E2E TS Delta', tsSource);
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0, { timeout: 15_000 });
    await compileScript(page, 'pine', 'E2E Pine SMA', pineSource);
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0, { timeout: 15_000 });
    await compileScript(page, 'python', 'E2E Python SMA', pythonSource);
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0, { timeout: 40_000 });
    await saveWorkspace(page);

    const doc = await page.evaluate(() => window.ochart.loadWorkspace());
    const studies = doc?.layouts[0]?.panes[0]?.studies ?? [];
    expect(studies.map((s) => s.pluginId.replace(/-[0-9a-f]{8}$/, '-*'))).toEqual([
      'script-javascript-*', 'script-typescript-*', 'pine-*', 'python-*',
    ]);
    expect(studies[0]?.pane).toBe(1);
    expect(studies[1]?.pane).toBe('overlay');
    expect(studies[2]?.pane).toBe('overlay');
    expect(studies[3]?.pane).toBe(1);
    expect(studies[2]?.pluginId).toMatch(/^pine-/);
    expect(studies[3]?.pluginId).toMatch(/^python-/);
    // No indicator error banner is visible.
    const visibleErrors = await page.evaluate(() => [...document.querySelectorAll('.ochart-form-error')]
      .filter((node) => !node.closest('.ochart-dialog') && node.textContent && node.textContent.trim().length > 0)
      .map((node) => node.textContent));
    expect(visibleErrors).toEqual([]);

    // Edit JS script settings (inputs/styles) from the Active tab.
    const rowJs = await activeRow(page, 'E2E JS Range');
    await rowJs.locator('button[title="Edit indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-title')).toContainText('E2E JS Range settings');
    await page.getByLabel('Length', { exact: true }).fill('5');
    await page.getByLabel('Line color', { exact: true }).fill('#ff00aa');
    await page.locator('button[title="Save indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);

    // Edit TS script source and recompile (deterministic new id replaces the study reference).
    const rowTs = await activeRow(page, 'E2E TS Delta');
    const oldTsId = studies[1]?.pluginId as string;
    await rowTs.locator('button[title="Edit source code"]').click();
    const textarea = page.getByRole('textbox', { name: 'Script source', exact: true });
    await expect(textarea).toHaveValue(/E2E TS Delta/);
    await textarea.fill(tsSource.replace('* 1);', '* 2);'));
    await page.locator('button[title="Save and recompile source"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    await saveWorkspace(page);
    const docEdited = await page.evaluate(() => window.ochart.loadWorkspace());
    const editedStudies = docEdited?.layouts[0]?.panes[0]?.studies ?? [];
    expect(editedStudies.length).toBe(4);
    expect(editedStudies[1]?.pluginId).toMatch(/^script-typescript-/);
    expect(editedStudies[1]?.pluginId).not.toBe(oldTsId);
    expect(editedStudies[0]?.inputs.period).toBe(5);
    expect(editedStudies[0]?.styles.line).toBe('#ff00aa');

    // Reload: scripts are restored from scripts/index.json before the workspace resolves them.
    await page.reload();
    await page.waitForFunction(() => typeof window.ochart === 'object');
    await page.locator('canvas').first().waitFor();
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies.length,
    ).toBe(4);
    const afterReloadErrors = await page.evaluate(() => [...document.querySelectorAll('.ochart-form-error')]
      .filter((node) => !node.closest('.ochart-dialog') && node.textContent && node.textContent.trim().length > 0)
      .map((node) => node.textContent));
    expect(afterReloadErrors).toEqual([]);
    await openIndicators(page);
    await page.getByLabel('Filter indicators').fill('e2e');
    await expect(page.locator('.ochart-picker-list .ochart-picker-row')).toHaveCount(4);
    await expect(page.locator('.ochart-picker-list')).toContainText('Custom / Scripts');
    await expect(page.locator('.ochart-picker-list [data-plugin-id^="python-"]')).toContainText('Pane');
    await expect(page.locator('.ochart-picker-list [data-plugin-id^="pine-"]')).toContainText('Overlay');
    await page.locator('button[title="Close dialog"]').click();

    // Restored Python script metadata is still editable after reload.
    const rowPython = await activeRow(page, 'E2E Python SMA');
    await rowPython.locator('button[title="Edit indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-title')).toContainText('E2E Python SMA settings');
    await page.getByLabel('Length', { exact: true }).fill('4');
    await page.locator('button[title="Save indicator settings"]').click();
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);

    // Delete the JS script from Active: row disappears and other scripts remain registered.
    const rowJs2 = await activeRow(page, 'E2E JS Range');
    await rowJs2.locator('button[title="Delete script"]').click();
    await expect(page.locator('.ochart-object-row[data-study-id]')).toHaveCount(3);
    await page.locator('button[title="Close dialog"]').click();
    await saveWorkspace(page);
    const manifest = JSON.parse(await page.evaluate(() => window.ochart.readWorkspaceFile('scripts/index.json')));
    expect(manifest.entries.length).toBe(3);
    expect(manifest.entries.some((entry: { id: string }) => entry.id.startsWith('script-javascript-'))).toBe(false);
    const afterDeleteStudies = (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.studies ?? [];
    expect(afterDeleteStudies.length).toBe(3);

    // Clear errors for invalid scripts in every language, without closing the dialog.
    await compileScript(page, 'pine', 'Bad Pine', '//@version=4\nstudy("Old")\nplot(close)');
    await expect(page.locator('.ochart-dialog-backdrop .ochart-form-error').last()).toContainText(/version|unsupported/i);
    await page.getByLabel('Language').selectOption('python');
    await page.getByLabel('Script source').fill('import os\nos.listdir(".")');
    await page.locator('button[title="Compile script and add to the chart"]').click();
    await expect(page.locator('.ochart-dialog-backdrop .ochart-form-error').last()).toContainText(/blocked/i);
    await page.getByLabel('Language').selectOption('javascript');
    await page.getByLabel('Script name').fill('Bad JS');
    await page.getByLabel('Script source').fill("defineStudy({ name: 'Bad JS' });\nthrow new Error('e2e runtime boom');");
    await page.locator('button[title="Compile script and add to the chart"]').click();
    await expect(page.locator('.ochart-dialog-backdrop .ochart-form-error').last()).toContainText(/e2e runtime boom/);
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await iso.close();
  }
});
