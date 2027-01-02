import { _electron as electron, expect, test, type ElectronApplication, type Page } from '@playwright/test';

async function launchApp(): Promise<{ app: ElectronApplication; page: Page }> {
  const exe = process.env.OCHART_E2E_EXE;
  const app = await electron.launch(exe
    ? { executablePath: exe, args: ['--disable-gpu'] }
    : { args: ['.', '--disable-gpu'] });
  const page = await app.firstWindow();
  await page.waitForLoadState('domcontentloaded');
  await page.waitForFunction(() => typeof window.ochart === 'object');
  await page.locator('canvas').first().waitFor();
  return { app, page };
}

test('renderer sandbox, CSP and O-Chart identity', async () => {
  const { app, page } = await launchApp();
  try {
    await expect(page).toHaveTitle('O-Chart');
    const env = await page.evaluate(async () => {
      const networkBlocked = await fetch('https://data-api.binance.vision/api/v3/time')
        .then(() => false, () => true);
      const localFileBlocked = await fetch('file:///C:/Windows/win.ini')
        .then((r) => !r.ok, () => true);
      return {
        bridge: typeof window.ochart,
        bridgeFrozen: Object.isFrozen(window.ochart),
        nodeRequire: typeof (globalThis as { require?: unknown }).require,
        nodeProcess: typeof (globalThis as { process?: unknown }).process,
        theme: getComputedStyle(document.documentElement).colorScheme,
        networkBlocked,
        localFileBlocked,
        text: document.body.innerText,
      };
    });
    expect(env.bridge).toBe('object');
    expect(env.bridgeFrozen).toBe(true);
    expect(env.nodeRequire).toBe('undefined');
    expect(env.nodeProcess).toBe('undefined');
    expect(env.theme).toBe('dark');
    expect(env.networkBlocked).toBe(true);
    expect(env.localFileBlocked).toBe(true);
    expect(env.text).toContain('O-Chart');
  } finally {
    await app.close();
  }
});

test('core chart interactions: chart types, volume, timeframes, pan/zoom/crosshair', async () => {
  const { app, page } = await launchApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    const canvas = page.locator('canvas').first();
    const style = page.locator('button[title="Chart style"]');
    await style.click();
    for (const name of ['Heikin Ashi', 'Line', 'Area', 'Bars', 'Candles']) {
      const option = page.getByRole('button', { name, exact: true });
      if (await option.count()) await option.first().click();
      await style.click();
    }
    await page.keyboard.press('Escape');

    const volume = page.locator('button[title="Toggle volume"]');
    await volume.click();
    await expect(volume).toHaveAttribute('aria-pressed', /true|false/);

    const interval = page.locator('button[title="Change interval"]');
    await interval.click();
    const oneMinute = page.getByRole('button', { name: '1m', exact: true });
    if (await oneMinute.count()) await oneMinute.first().click();

    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (box) {
      await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.4);
      await page.mouse.wheel(0, -240);
      await page.mouse.move(box.x + box.width * 0.55, box.y + box.height * 0.45);
      await page.mouse.down();
      await page.mouse.move(box.x + box.width * 0.45, box.y + box.height * 0.45, { steps: 5 });
      await page.mouse.up();
    }
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});

test('workspace: symbol search, drawing, layouts and persistence', async () => {
  const { app, page } = await launchApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await page.keyboard.press('Control+k');
    const search = page.getByLabel('Symbol search');
    await expect(search).toBeVisible();
    await search.fill('BTC');
    await page.keyboard.press('Escape');

    const canvas = page.locator('canvas').first();
    const box = await canvas.boundingBox();
    if (box) {
      const trend = page.locator('[aria-label="Drawing tools"] button[title^="Trend line"]').first();
      if (await trend.count()) {
        await trend.click();
        await page.mouse.move(box.x + 100, box.y + 120);
        await page.mouse.down();
        await page.mouse.move(box.x + 220, box.y + 180, { steps: 5 });
        await page.mouse.up();
      }
    }
    await page.locator('button[title="Layouts"]').click();
    const grid = page.getByRole('button', { name: '2 x 2', exact: false }).first();
    if (await grid.count()) await grid.click();
    await expect(page.locator('canvas').first()).toBeVisible();
    await page.keyboard.press('Control+s');
    await expect.poll(async () =>
      (await page.evaluate(() => window.ochart.loadWorkspace()))?.layouts[0]?.panes[0]?.drawings.length ?? 0,
    ).toBeGreaterThan(0);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
test('indicators and sandboxed script runtime in the running app', async () => {
  const { app, page } = await launchApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    await page.locator('button[title="Indicators and scripts (/)"]').click();
    await page.getByRole('button', { name: 'SMA', exact: false }).first().click();
    await page.locator('button[title="Add selected indicator to the active chart"]').click();
    await page.locator('button[title="Indicators and scripts (/)"]').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    const activeRows = await page.locator('.ochart-object-row').allTextContents();
    expect(activeRows.some((row) => row.includes('sma'))).toBe(true);
    await page.getByRole('button', { name: 'Script editor', exact: true }).click();
    await page.getByLabel('Script name').fill('QA EMA');
    await page.getByLabel('Script source').fill(
      "defineStudy({ name: 'QA EMA', pane: 'overlay', inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 5 }], styles: [{ key: 'line', label: 'Color', default: '#2dd4bf' }] });\nplot('QA EMA', bars.map((b) => b.close));",
    );
    await page.locator('button[title="Compile script and add to the chart"]').click();
    await page.locator('button[title="Indicators and scripts (/)"]').click();
    await page.getByRole('button', { name: 'Active', exact: true }).click();
    await expect(page.locator('.ochart-object-row').last()).toContainText('script-javascript-');

    await page.locator('button[title="Close dialog"]').click();

    // Unsupported Pine version must produce a clear error, not hang or crash.
    await page.locator('button[title="Indicators and scripts (/)"]').click();
    await page.getByRole('button', { name: 'Script editor', exact: true }).click();
    await page.getByLabel('Language').selectOption('pine');
    await page.getByLabel('Script source').fill('//@version=4\nstudy("Old")');
    await page.locator('button[title="Compile script and add to the chart"]').click();
    await expect(page.locator('.ochart-form-error').last()).toContainText(/version|unsupported/i);
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
test('Pine v5 subset and Python scripts execute in the running app sandbox', async () => {
  const { app, page } = await launchApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    const compile = async (language: string, source: string): Promise<string> => {
      await page.locator('button[title="Indicators and scripts (/)"]').click();
      await page.getByRole('button', { name: 'Script editor', exact: true }).click();
      await page.getByLabel('Language').selectOption(language);
      await page.getByLabel('Script source').fill(source);
      await page.locator('button[title="Compile script and add to the chart"]').click();
      const closed = await expect(page.locator('.ochart-dialog-backdrop'))
        .toHaveCount(0, { timeout: 8000 })
        .then(() => true, () => false);
      if (!closed) return (await page.locator('.ochart-form-error').first().textContent()) ?? 'script error';
      await page.locator('button[title="Indicators and scripts (/)"]').click();
      await page.getByRole('button', { name: 'Active', exact: true }).click();
      const last = await page.locator('.ochart-object-row').last().textContent();
      await page.locator('button[title="Close dialog"]').last().click();
      await expect(page.locator('.ochart-dialog-backdrop')).toHaveCount(0);
      return last ?? '';
    };

    const pine = await compile('pine', [
      '//@version=5',
      'indicator("QA Pine", overlay=true)',
      'len = input.int(5, "Length")',
      'ma = ta.sma(close, len)',
      'plot(ma, "QA Pine MA", color=color.teal)',
    ].join('\n'));
    expect(pine).toContain('pine-');

    const python = await compile('python', [
      "STUDY = {'name': 'QA Python', 'pane': 'overlay', 'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3}], 'styles': [{'key': 'line', 'label': 'Color', 'default': '#2dd4bf'}]}",
      'def compute(bars, inputs):',
      "    alpha = 2.0 / (int(inputs['period']) + 1)",
      '    prev = None',
      '    values = []',
      '    for bar in bars:',
      "        prev = bar['close'] if prev is None else alpha * bar['close'] + (1 - alpha) * prev",
      '        values.append(prev)',
      "    ochart_plot('QA Python', values, {'color': styles['line'], 'kind': 'line'})",
    ].join('\n'));
    expect(python).toContain('python-');
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
test('personalised appearance colours apply to canvas, persist and reset (#224)', async () => {
  const { app, page } = await launchApp();
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  try {
    const bgHex = (): Promise<string> => page.evaluate(() => {
      const canvas = document.querySelector('.ochart-pane-canvas canvas') as HTMLCanvasElement | null;
      if (!canvas) return '';
      const ctx = canvas.getContext('2d');
      if (!ctx) return '';
      const data = ctx.getImageData(2, 2, 1, 1).data;
      return '#' + [data[0], data[1], data[2]].map((v) => (v ?? 0).toString(16).padStart(2, '0')).join('');
    });
    await page.evaluate(() => window.ochart.writeWorkspaceFile('appearance.json', '{}'));
    await page.reload();
    await page.locator('.ochart-pane-canvas canvas').first().waitFor();
    await expect.poll(bgHex).toBe('#0b0f14');

    await page.locator('button[title="Chart settings"]').click();
    await page.getByLabel('Chart background').fill('#123456');
    await page.getByLabel('Rising bars').fill('#00ff88');
    await page.locator('button[title="Apply settings"]').click();
    await expect.poll(bgHex).toBe('#123456');
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--up').trim())).toBe('#00ff88');

    await page.waitForTimeout(500);
    await page.reload();
    await page.locator('.ochart-pane-canvas canvas').first().waitFor();
    await expect.poll(bgHex).toBe('#123456');

    await page.locator('button[title="Chart settings"]').click();
    await page.locator('button[title="Reset to defaults"]').click();
    await expect.poll(bgHex).toBe('#0b0f14');
    expect(await page.evaluate(() => getComputedStyle(document.querySelector('.ochart-shell')!).getPropertyValue('--up').trim())).toBe('#34d399');
    expect(errors).toEqual([]);
  } finally {
    await app.close();
  }
});
