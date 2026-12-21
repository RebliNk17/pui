// Browser coverage for the four full Factory settings concepts. No native settings change.
const assert=require('node:assert/strict');
const {pathToFileURL}=require('node:url');
const path=require('node:path');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
(async()=>{
  const browser=await chromium.launch({headless:true,executablePath:process.env.CHROME_BIN});
  try{
    const p=await browser.newPage({viewport:{width:1440,height:920}}),errors=[];
    p.on('pageerror',e=>errors.push(e.message));
    await p.goto(pathToFileURL(path.resolve(__dirname,'../docs/mockups/software-factory-task-desk.html')).href);
    const btn=s=>p.getByRole('button',{name:s,exact:true});
    const choose=async(id,value)=>{await p.locator('#'+id).click();await p.getByRole('option',{name:value,exact:true}).click()};
    const groups=[['Default instructions','Repository context','Stage instructions','Blueprints'],['Recovery','Approval & limits','Stage permissions'],['Automatic triggers'],['Workspace audit','Demo controls']];
    const sections=groups.flat();
    const open=async(d,k)=>{if(d===2)await choose('studio-document',k);else{if(d===3)await p.locator('.setup-step').nth(groups.findIndex(g=>g.includes(k))).click();await p.locator(`.setting-link[data-pick="${k}"]`).click()}};
    for(const width of [1440,390]){
      await p.setViewportSize({width,height:920});
      for(let d=0;d<4;d++){
        await p.locator('.concept-switch button').nth(d).click();
        for(const s of sections){
          await open(d,s);
          assert.equal(await p.locator('.set-heading h2').textContent(),s);
          assert.ok(await p.locator('#settings-study').evaluate(e=>e.scrollWidth<=e.clientWidth+1),`Overflow: ${width}/${d}/${s}`);
          assert.match(await p.locator('.set-intro').innerText(),/this Factory only/);
        }
      }
    }
    await p.setViewportSize({width:1440,height:920});await p.locator('.concept-switch button').nth(0).click();await open(0,'Default instructions');
    const editor=p.locator('#doc-base');await editor.fill('Follow Collection interface contracts.');
    await editor.evaluate(el=>{const range=document.createRange();range.selectNodeContents(el);const s=getSelection();s.removeAllRanges();s.addRange(range)});
    await btn('Paragraph').click();await btn('Bold').click();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await btn('Preview').click();assert.equal(await editor.getAttribute('contenteditable'),null);await btn('Edit').click();
    await p.reload();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await btn('Restore default').click();await btn('Close').click();assert.match(await editor.innerText(),/Follow Collection/);
    await p.locator('.concept-switch button').nth(2).click();assert.match(await p.locator('#studio-preview').innerText(),/Follow Collection/);
    await editor.fill('Keep domain logic separate from presentation.');assert.match(await p.locator('#studio-preview').innerText(),/Keep domain logic separate/);
    await open(2,'Stage instructions');await choose('recipe-stage','Build');assert.match(await p.locator('#doc-stage3').innerText(),/Keep domain logic/);
    await p.locator('#doc-stage3').fill('Use the Collection design brief.');assert.match(await p.locator('#studio-preview').innerText(),/Use the Collection design brief/);
    await p.locator('.concept-switch button').nth(3).click();await btn('Mark reviewed & continue').click();assert.match(await p.locator('.steps').innerText(),/1 of 4 reviewed/);
    await btn('Back to tasks').click();await btn('New task').click();await p.locator('#nt').fill('Check Factory defaults');await p.locator('#no').fill('Use the configured instructions');await p.locator('#nc').fill('Snapshot is readable');await btn('Add to queue').click();
    assert.equal(await p.evaluate(()=>current().factoryDefault),'Keep domain logic separate from presentation.');
    await btn('Factory settings').click();await p.locator('.concept-switch button').nth(0).click();await open(0,'Default instructions');await btn('Restore default').click();await p.locator('#sheet').getByRole('button',{name:'Restore default',exact:true}).click();
    assert.match(await editor.innerText(),/Work from the brief/);assert.equal(await p.evaluate(()=>current().factoryDefault),'Keep domain logic separate from presentation.');
    assert.deepEqual(errors,[]);console.log('Passed: 4 layouts × 10 sections at desktop and mobile widths; rich editing, restore, preview, reload, worker preview, checklist, and task instruction snapshots.');
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
