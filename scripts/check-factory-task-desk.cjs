// Optional browser validation for the standalone design study. No native Factory operations.
// PLAYWRIGHT_MODULE=/path/to/playwright CHROME_BIN=/path/to/chrome node scripts/check-factory-task-desk.cjs
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const file = path.resolve(__dirname, '../docs/mockups/software-factory-task-desk.html');
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME_BIN, headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 1440, height: 920 } });
    const errors = [];
    page.on('pageerror', e => errors.push(e.message));
    await page.goto(pathToFileURL(file).href);
    const button = (name) => page.getByRole('button', { name, exact: true });
    const sim = async (kind) => {
      await button('Test a restart').click();
      await page.locator('#labtype').selectOption(kind);
      await button('Run simulation').click();
    };
    const reset = async () => {
      await button('Reset demo').click();
      await page.locator('#sheet').getByRole('button', { name: 'Reset demo', exact: true }).click();
    };
    assert.equal(await page.locator('h1').textContent(), 'Vulnerabilities Fixer');
    assert.ok((await page.locator('#rail').boundingBox()).x < (await page.locator('#detail').boundingBox()).x);
    await page.locator('[data-pick="1041"]').click();
    assert.equal(await page.locator('h1').textContent(), 'Clarify review labels');
    await sim('App relaunches');
    assert.equal(await page.evaluate(() => current().status), 'gate');
    await page.locator('[data-pick="1042"]').click();
    assert.deepEqual(await page.evaluate(() => [current().status,current().at,current().retries]), ['running',3,1]);
    await sim('App reconnects to a live worker');
    assert.equal(await page.evaluate(() => current().retries), 1);
    await page.clock.install();
    await sim('Worker exits unexpectedly');
    await page.clock.runFor(10500);
    assert.deepEqual(await page.evaluate(() => [current().status,current().at,current().tries[3]]), ['gate',5,3]);
    await button('Review release').click();
    await button('Close').click();
    assert.equal(await page.evaluate(() => current().status), 'gate');
    await button('Review release').click();
    await button('Approve sample release').click();
    assert.equal(await page.evaluate(() => current().status), 'shipped');
    for (const kind of ['Checkpoint is missing','Candidate changed','Host command outcome unknown']) {
      await reset(); await sim(kind);
      assert.deepEqual(await page.evaluate(() => [current().status,current().retries]), ['blocked',0]);
    }
    await reset(); await sim('Worker exits unexpectedly'); await sim('Worker exits unexpectedly'); await sim('Worker exits unexpectedly');
    assert.deepEqual(await page.evaluate(() => [current().status,current().retries]), ['blocked',2]);
    await reset(); await button('Recovery settings →').click();
    await page.locator('#pa').uncheck(); await page.locator('#pw').uncheck(); await button('Save settings').click();
    await button('Tasks').click(); await sim('Worker exits unexpectedly');
    assert.equal(await page.evaluate(() => current().status), 'interrupted');
    await page.reload(); assert.equal(await page.evaluate(() => current().status), 'interrupted');
    await button('Resume Evaluate').click(); assert.equal(await page.evaluate(() => current().tries[3]), 2);
    await button('Intake').click(); await page.locator('[data-pick="FAC-44"]').click();
    await button('Draft task from ticket').click(); await page.locator('#nc').fill('Report shows the owner.');
    await button('Add to queue').click(); assert.equal(await page.locator('h1').textContent(),'Include owners in reports');
    assert.equal(await page.evaluate(() => current().status), 'queued');
    await page.locator('#find').fill('Normalize'); assert.equal(await page.locator('[data-pick]').count(), 1);
    for (const [nav, names] of [['Library',['Repository context','Stage instructions','Blueprints']],['Policies',['Recovery','Approval & limits','Stage permissions','Automatic triggers']],['Activity',['all','Human','Agent','System']]]) {
      await button(nav).click(); for (const name of names) { await page.locator(`[data-pick="${name}"]`).click(); assert.ok(await page.locator('h1').isVisible()); }
    }
    await page.setViewportSize({ width: 390, height: 844 }); await button('Tasks').click();
    await page.locator('[data-pick="1042"]').click(); assert.ok(await page.locator('h1').isVisible());
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await button('Back to list').click(); assert.ok(await page.locator('#rail').isVisible());
    const opaque = await browser.newPage(); opaque.on('pageerror', e => errors.push(e.message));
    await opaque.route('http://factory.test/**', route => route.fulfill({contentType:'text/html', body:route.request().url().endsWith('/preview') ? fs.readFileSync(file,'utf8') : '<iframe sandbox="allow-scripts" src="/preview" style="width:1100px;height:800px"></iframe>'}));
    await opaque.goto('http://factory.test/');
    const f = opaque.frameLocator('iframe'); await f.getByRole('button',{name:'Test a restart',exact:true}).click();
    await f.getByRole('button',{name:'Run simulation',exact:true}).click(); await f.getByText('Evaluate is running',{exact:true}).waitFor();
    assert.deepEqual(errors, []);
    console.log('Passed: desktop selection; restart/reconnect, automatic continuation and release consent; retry ceiling and unsafe states; policy persistence; intake, navigation, mobile and opaque preview.');
  } finally { await browser.close(); }
})().catch(e => { console.error(e);process.exitCode=1; });
