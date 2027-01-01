import { _electron as electron } from '@playwright/test';

const app = await electron.launch({ args: ['.', '--disable-gpu'] });
const page = await app.firstWindow();
page.on('console', (m) => console.log('CONSOLE', m.type(), m.text()));
page.on('requestfailed', (r) => console.log('REQFAILED', r.url(), r.failure()?.errorText));
page.on('response', (r) => { if (r.status() >= 400) console.log('RESP', r.status(), r.url()); });
await page.waitForTimeout(1000);
await page.locator('button[title="Indicators and scripts (/)"]').click();
await page.getByRole('button', { name: 'Script editor', exact: true }).click();
await page.getByLabel('Script source').fill("defineStudy({ name: 'QA EMA', pane: 'overlay', inputs: [], styles: [] }); plot('QA', bars.map(b=>b.close));");
await page.locator('button[title="Compile script and add to the chart"]').click();
await page.waitForTimeout(2000);
console.log('ERROR_TEXT', await page.locator('.ochart-form-error').first().textContent());
await app.close();