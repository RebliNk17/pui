// Browser checks for the Factory-only Handbook prototype; no native settings change.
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
    const btn=s=>p.getByRole('button',{name:s,exact:true}),section=s=>p.locator(`.setting-link[data-pick="${s}"]`).click();
    const choose=async(id,value)=>{await p.locator('#'+id).click();await p.getByRole('option',{name:value,exact:true}).click()};
    const ask=async text=>{if(!await p.locator('#ask-input').isVisible())await p.locator('#handbook-ask>summary').click();await p.locator('#ask-input').fill(text);await btn('Preview change').click()};
    for(const width of [1440,390]){
      await p.setViewportSize({width,height:920});
      assert.equal(await p.locator('.document-index .setting-link:visible').count(),3);
      for(const s of ['Instructions','Run rules','Automation']){
        await section(s);assert.equal(await p.locator('.set-heading h2').innerText(),s);
        assert.ok(await p.locator('#handbook-ask>summary').isVisible());assert.equal(await p.locator('input[type=checkbox]').count(),0);
        assert.ok(await p.locator('#settings-study').evaluate(e=>e.scrollWidth<=e.clientWidth+1),`${width}/${s} overflow`);
      }
    }
    await p.setViewportSize({width:1440,height:920});await section('Instructions');
    const editor=p.locator('#doc-base');await editor.fill('Follow Collection interface contracts.');
    await editor.evaluate(el=>{const range=document.createRange();range.selectNodeContents(el);const s=getSelection();s.removeAllRanges();s.addRange(range)});
    await btn('Paragraph').click();await btn('Bold').click();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await btn('Preview').click();assert.equal(await editor.getAttribute('contenteditable'),null);await btn('Edit').click();
    await p.reload();assert.match(await editor.innerHTML(),/<(b|strong)>Follow Collection/);
    await ask('Add instruction: Keep the UI separate from data access.');assert.ok(!(await editor.innerText()).includes('data access'));
    await btn('Cancel').click();assert.ok(!(await editor.innerText()).includes('data access'));
    await ask('Add instruction: Keep the UI separate from data access.');await btn('Apply change').click();assert.match(await editor.innerText(),/data access/);
    await p.locator('#fold-recipes>summary').click();await choose('recipe-stage','Build');assert.match(await p.locator('#doc-stage3').innerText(),/Keep domain logic/);
    await p.locator('#doc-stage3').fill('Use the Collection design brief.');await p.locator('#fold-context>summary').click();assert.ok(await p.locator('#doc-architecture').isVisible());
    await section('Run rules');const sw=p.getByRole('switch',{name:'Restart a disconnected worker'});assert.equal(await sw.getAttribute('aria-checked'),'true');await sw.focus();await p.keyboard.press('Space');assert.equal(await sw.getAttribute('aria-checked'),'false');assert.equal(await p.evaluate(()=>db.autoWorker),false);
    await ask('Run two tasks at a time');assert.equal(await p.evaluate(()=>db.lanes),3);await btn('Apply change').click();assert.equal(await p.locator('#pn').evaluate(e=>e.value),'2');
    await ask('Retry interrupted work once');await p.locator('#ask-input').fill('Disable approvals');assert.equal(await btn('Apply change').count(),0);await btn('Preview change').click();assert.match(await p.locator('#ask-result').innerText(),/No change proposed/);assert.equal(await p.evaluate(()=>db.limit),2);
    await p.locator('#fold-safety>summary').click();await p.locator('#pr0').click();await btn('Close').click();assert.equal(await p.evaluate(()=>db.rules[0]),true);await p.locator('#pr0').click();await btn('Apply setting').click();assert.equal(await p.evaluate(()=>db.rules[0]),false);
    await section('Automation');
    const suggestions=p.locator('.ask-examples button');
    const jiraAction=async action=>assert.deepEqual(await suggestions.allTextContents(),['Turn Jira watching '+action]);
    await jiraAction('on');await p.locator('#jw').click();await jiraAction('off');
    await p.locator('#jw').click();await jiraAction('on');await btn('Turn Jira watching on').click();
    await jiraAction('on');assert.equal(await p.evaluate(()=>db.watch),false);
    await btn('Apply change').click();assert.equal(await p.locator('#jw').getAttribute('aria-checked'),'true');await jiraAction('off');
    const auditSize=await p.evaluate(()=>db.events.length);await ask('Turn Jira watching on');assert.equal(await btn('Apply change').count(),0);assert.equal(await p.evaluate(()=>db.events.length),auditSize);
    await btn('Turn Jira watching off').click();await p.locator('#jw').click();assert.equal(await btn('Apply change').count(),0);await jiraAction('on');await p.locator('#jw').click();await jiraAction('off');
    await p.locator('#fold-jira>summary').click();await p.locator('#jx').click();await btn('Apply setting').click();assert.equal(await p.evaluate(()=>db.autoJira),true);
    await p.locator('#fold-pr>summary').click();await p.locator('#pt0').click();assert.equal(await p.evaluate(()=>db.prFlags[0]),true);
    await p.locator('#fold-jobs>summary').click();await p.locator('#jobs').fill('nightly');await p.locator('#jobs').blur();
    await p.reload();assert.deepEqual(await p.evaluate(()=>[db.lanes,db.autoWorker,db.watch,db.autoJira,db.schedules,db.recipes[3][0]]),[2,false,true,true,['nightly'],'Use the Collection design brief.']);
    await section('Automation');await jiraAction('off');
    await section('Run rules');await choose('pl','1');assert.ok((await suggestions.allTextContents()).includes('Retry interrupted work twice'));
    await section('Instructions');assert.ok((await suggestions.allTextContents()).includes('Run one task at a time'));
    await ask('Add instruction: Keep the UI separate from data access.');assert.equal(await btn('Apply change').count(),0);
    await btn('Add instruction: Summarize any open decisions at handoff.').click();await btn('Apply change').click();assert.ok(!(await suggestions.allTextContents()).some(q=>q.startsWith('Add instruction:')));
    await btn('Back to tasks').click();await btn('New task').click();await p.locator('#nt').fill('Check Factory defaults');await p.locator('#no').fill('Use configured instructions');await p.locator('#nc').fill('Snapshot is readable');await btn('Add to queue').click();
    const snapshot=await p.evaluate(()=>current().factoryDefault);assert.match(snapshot,/data access/);
    await btn('Factory settings').click();await p.locator('.composer-doc:visible').first().getByRole('button',{name:'Restore default'}).click();await p.locator('#sheet').getByRole('button',{name:'Restore default',exact:true}).click();assert.match(await editor.innerText(),/Work from the brief/);assert.equal(await p.evaluate(()=>current().factoryDefault),snapshot);
    assert.deepEqual(errors,[]);console.log('Passed: consolidated Handbook, rich defaults and snapshots, inline proposals, keyboard switches, protected changes, persistence, desktop and mobile.');
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
