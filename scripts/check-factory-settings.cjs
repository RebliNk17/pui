// Browser coverage for the four Factory settings concepts. No native settings change.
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
    const deck=p.locator('.concept-switch button'),view=d=>deck.nth(d).click();
    const section=s=>p.locator(`.setting-link[data-pick="${s}"]`).click();
    const headings=['Default instructions','Your team brief','How should this Factory run?','Change one thing.'];
    for(const width of [1440,390]){
      await p.setViewportSize({width,height:920});
      for(let d=0;d<4;d++){
        await view(d);
        if(d===0){for(const s of ['Repository context','Stage instructions','Blueprints','Recovery','Approval & limits','Stage permissions','Automatic triggers','Workspace audit','Demo controls','Default instructions']){await section(s);assert.equal(await p.locator('.set-heading h2').textContent(),s)}}
        else {assert.equal(await p.locator('.setting-link').count(),0);assert.ok(await btn('Open full Handbook').isVisible());}
        assert.ok(await p.getByRole('heading',{name:headings[d],exact:true}).isVisible());
        assert.ok(await p.locator('#settings-study').evaluate(e=>e.scrollWidth<=e.clientWidth+1),`Overflow: ${width}/${d}`);
        assert.match(await p.locator('.set-intro').innerText(),/this Factory only/);
        if(d){await btn('Open full Handbook').click();assert.ok(await p.locator('.handbook-layout').isVisible())}
      }
    }
    await p.setViewportSize({width:1440,height:920});await view(0);await section('Default instructions');
    const editor=p.locator('#doc-base');await editor.fill('Follow Collection interface contracts.');
    await editor.evaluate(el=>{const range=document.createRange();range.selectNodeContents(el);const s=getSelection();s.removeAllRanges();s.addRange(range)});
    await btn('Paragraph').click();await btn('Bold').click();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await btn('Preview').click();assert.equal(await editor.getAttribute('contenteditable'),null);await btn('Edit').click();
    await p.reload();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await view(1);assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);await btn('Restore default').click();await btn('Close').click();assert.match(await editor.innerText(),/Follow Collection/);
    await editor.fill('Keep domain logic separate from presentation.');await btn('View policy').click();assert.equal(await p.locator('.set-heading h2').innerText(),'Approval & limits');
    await view(2);const protectedBefore=await p.evaluate(()=>JSON.stringify([db.rules,db.paths,db.autoApp,db.autoWorker,db.richDocs,db.tasks]));
    await p.locator('#preset-0').click();assert.equal(await p.evaluate(()=>db.lanes),3);await btn('Apply Careful preset').click();
    assert.deepEqual(await p.evaluate(()=>[db.defaultMode,db.lanes]),['Stage-gated',1]);
    assert.equal(await p.evaluate(()=>JSON.stringify([db.rules,db.paths,db.autoApp,db.autoWorker,db.richDocs,db.tasks])),protectedBefore);
    await view(3);await btn('Retry interrupted work once').click();assert.equal(await p.evaluate(()=>db.limit),2);await btn('Apply change').click();assert.equal(await p.evaluate(()=>db.limit),1);
    await p.locator('#ask-input').fill('Run two tasks at a time');await btn('Preview change').click();assert.equal(await p.evaluate(()=>db.lanes),1);
    await p.locator('#ask-input').fill('Disable approvals');assert.equal(await btn('Apply change').count(),0);await btn('Preview change').click();assert.match(await p.locator('#ask-result').innerText(),/No change proposed/);
    await p.locator('#ask-input').fill('Run two tasks at a time');await btn('Preview change').click();await btn('Apply change').click();assert.equal(await p.evaluate(()=>db.lanes),2);
    await view(2);assert.equal(await p.locator('.preset-review h3').innerText(),'Custom');
    await btn('Open full Handbook').click();await section('Approval & limits');assert.equal(await p.locator('#pn').evaluate(e=>e.value),'2');
    await section('Stage instructions');await choose('recipe-stage','Build');assert.match(await p.locator('#doc-stage3').innerText(),/Keep domain logic/);
    await p.locator('#doc-stage3').fill('Use the Collection design brief.');
    await btn('Back to tasks').click();await btn('New task').click();await p.locator('#nt').fill('Check Factory defaults');await p.locator('#no').fill('Use configured instructions');await p.locator('#nc').fill('Snapshot is readable');await btn('Add to queue').click();
    assert.equal(await p.evaluate(()=>current().factoryDefault),'Keep domain logic separate from presentation.');
    await btn('Factory settings').click();await section('Default instructions');await btn('Restore default').click();await p.locator('#sheet').getByRole('button',{name:'Restore default',exact:true}).click();
    assert.match(await editor.innerText(),/Work from the brief/);assert.equal(await p.evaluate(()=>current().factoryDefault),'Keep domain logic separate from presentation.');
    await p.reload();assert.deepEqual(await p.evaluate(()=>[db.lanes,db.limit,db.recipes[3][0]]),[2,1,'Use the Collection design brief.']);
    assert.deepEqual(errors,[]);console.log('Passed: Handbook and its 10 sections; three simple settings concepts at desktop/mobile widths; rich editing, presets, confirmed natural-language changes, shared persistence, and task snapshots.');
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
