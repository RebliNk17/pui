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
    const nav = name => page.getByRole('navigation', {name:'Factory navigation'}).getByRole('button', {name,exact:true});
    const choose = async (id,name) => { await page.locator('#'+id).click(); await page.getByRole('option',{name,exact:true}).click(); };
    const sim = async (kind) => {
      await button('Test restart').click();
      await choose('labtype',kind);
      await button('Run simulation').click();
    };
    const reset = async () => {
      await button('Reset demo').click();
      await page.locator('#sheet').getByRole('button', { name: 'Reset demo', exact: true }).click();
    };
    assert.equal(await page.locator('h1').textContent(), 'Vulnerabilities Fixer');
    assert.ok((await page.locator('#rail').boundingBox()).x < (await page.locator('#detail').boundingBox()).x);
    assert.equal(await page.locator('.workspacebar,.tabs,[role=tablist]').count(), 0);
    await page.keyboard.press('/');
    assert.ok(await page.locator('#find').evaluate(el => el === document.activeElement && getComputedStyle(el).outlineStyle === 'none' && getComputedStyle(el).borderTopWidth === '0px' && getComputedStyle(el.closest('.search')).outlineStyle === 'solid'));
    await page.keyboard.type('Normalize'); assert.equal(await page.locator('[data-pick]').count(), 1);
    await page.keyboard.press('Escape'); assert.equal(await page.locator('[data-pick]').count(), 5);
    await page.keyboard.press('Tab'); assert.ok(await page.locator('#filter').evaluate(el => el === document.activeElement));
    assert.equal(await page.locator('select').count(),0);
    await page.keyboard.press('Enter'); await page.keyboard.press('End'); await page.keyboard.press('Escape');
    assert.equal(await page.locator('#filter').evaluate(e=>e.value),'All');
    await page.keyboard.press('ArrowDown'); await page.keyboard.type('que'); await page.keyboard.press('Enter');
    assert.equal(await page.locator('[data-pick]').count(),1); assert.match(await page.locator('[data-pick]').innerText(), /Queued.*Next: Understand/s);
    assert.equal(await page.locator('h1').textContent(),'Add an empty state to search');
    await page.locator('#find').fill('no such title'); assert.equal(await page.locator('article[data-task]').count(),0);
    await button('Show all tasks').click();
    await choose('filter','All states');
    await page.locator('[data-pick="1042"]').click();
    assert.match(await page.locator('[data-pick="1042"]').innerText(),/Interrupted.*Evaluate · 4\/6/s);
    assert.match(await page.locator('[data-pick="1041"]').innerText(),/Needs approval.*Release · 7\/7/s);
    await button('View checkpoint').click(); assert.ok(await page.locator('#evidence').evaluate(el => el.open));
    await page.locator('#brief > summary').click(); await page.locator('#history > summary').click();
    assert.equal(await page.locator('.task-fold[open]').count(), 3);
    await page.locator('[data-pick="1041"]').click(); assert.equal(await page.locator('.task-fold[open]').count(), 0);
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
    await reset(); await button('Recovery settings').click();
    await page.locator('#pa').uncheck(); await page.locator('#pw').uncheck(); await button('Save settings').click();
    await nav('Tasks').click(); await sim('Worker exits unexpectedly');
    assert.equal(await page.evaluate(() => current().status), 'interrupted');
    await page.reload(); assert.equal(await page.evaluate(() => current().status), 'interrupted');
    await button('Resume Evaluate').click(); assert.equal(await page.evaluate(() => current().tries[3]), 2);
    await nav('Tickets').click(); await page.locator('[data-pick="FAC-44"]').click();
    await button('Draft task from ticket').click(); await page.locator('#nc').fill('Report shows the owner.');
    await page.locator('#sheet summary').filter({hasText:'Design documents & coding rules'}).click();
    for (const [i,doc] of ['PRD','HLD','LLD'].entries()) await page.locator('#doc'+i).fill('docs/collection/'+doc+'.md');
    await page.locator('#designRules').fill('Keep domain logic outside the view.');
    await button('Add to queue').click(); assert.equal(await page.locator('h1').textContent(),'Include owners in reports');
    assert.equal(await page.evaluate(() => current().status), 'queued');
    await page.locator('#brief > summary').click();
    assert.match(await page.locator('#brief').innerText(),/docs\/collection\/LLD.md/);
    assert.match(await page.locator('#brief').innerText(),/Keep domain logic outside the view/);
    await page.locator('#find').fill('Normalize'); assert.equal(await page.locator('[data-pick]').count(), 1);
    for (const [dest, names] of [['Library',['Repository context','Stage instructions','Blueprints']],['Policies',['Recovery','Approval & limits','Stage permissions','Automatic triggers']],['Activity',['all','Human','Agent','System']]]) {
      await nav(dest).click();
      for (const name of names) {
        await page.locator(`[data-pick="${name}"]`).click(); assert.ok(await page.locator('h1').isVisible());
        if (name === 'Repository context') for (const action of ['Add decision', 'Add service']) {
          const gap = await button(action).evaluate(el => el.getBoundingClientRect().top - el.previousElementSibling.getBoundingClientRect().bottom);
          assert.ok(gap >= 12 && gap < 18, `${action}: expected a 12px divider gap, measured ${gap}`);
        }
      }
    }
    await page.setViewportSize({ width: 390, height: 844 }); await nav('Tasks').click();
    assert.equal(await page.locator('#find').inputValue(), 'Normalize');
    await page.locator('#find').fill('');
    assert.ok(await page.locator('#find').evaluate(el => el.offsetWidth > 100 && el.getBoundingClientRect().right < document.querySelector('#filter').getBoundingClientRect().left));
    await page.locator('[data-pick="1042"]').click(); assert.ok(await page.locator('h1').isVisible());
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await button('Back to list').click(); assert.ok(await page.locator('#rail').isVisible());
    const opaque = await browser.newPage(); opaque.on('pageerror', e => errors.push(e.message));
    await opaque.route('http://factory.test/**', route => route.fulfill({contentType:'text/html', body:route.request().url().endsWith('/preview') ? fs.readFileSync(file,'utf8') : '<iframe sandbox="allow-scripts" src="/preview" style="width:1100px;height:800px"></iframe>'}));
    await opaque.goto('http://factory.test/');
    const f = opaque.frameLocator('iframe'); await f.getByRole('button',{name:'Test restart',exact:true}).click();
    await f.getByRole('button',{name:'Run simulation',exact:true}).click(); await f.getByText('Evaluate is running',{exact:true}).waitFor();
    assert.deepEqual(errors, []);
    console.log('Passed: desktop selection; restart/reconnect, automatic continuation and release consent; retry ceiling and unsafe states; policy persistence; intake, navigation, mobile and opaque preview.');
  } finally { await browser.close(); }
})().catch(e => { console.error(e);process.exitCode=1; });
