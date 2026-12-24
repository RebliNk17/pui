import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { stripTypeScriptTypes } from 'node:module';
import { existsSync } from 'node:fs';
const sdk = process.env.PUI_PI_SDK || `${process.env.HOME}/.pi/agent/install/releases/1.5.0/node_modules/@earendil-works/pi-coding-agent/dist/index.js`;
const source=stripTypeScriptTypes(await readFile(new URL('../scripts/compaction.ts',import.meta.url),'utf8'));
const { installCompaction }=await import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`);
const fixture = Array.from({length:20},(_,i)=>({type:'message',id:`entry-${i}`,parentId:i?`entry-${i-1}`:null,timestamp:new Date(1700000000000+i*1000).toISOString(),message:{role:'user',content:[{type:'text',text:`Message ${i} `+'x'.repeat(1500)}],timestamp:1700000000000+i*1000}}));
function host(percent=70) {
  process.env.PUI_PI_SDK=sdk;
  const events=new Map(), statuses=[],calls=[];
  const pi={on:(n,f)=>events.set(n,f)};
  const ctx={model:{id:'fake',provider:'local',contextWindow:10000,maxTokens:1024,reasoning:false},thinkingLevel:'off',getContextUsage:()=>({tokens:8000,contextWindow:10000}),sessionManager:{getBranch:()=>fixture},modelRegistry:{streamSimple:(m,c,o)=>{calls.push({m,c,o});return {result:async()=>({role:'assistant',content:[{type:'text',text:'Summary of the earlier task.'}],stopReason:'stop',usage:{input:1,output:1,cacheRead:0,cacheWrite:0,totalTokens:2,cost:{input:0,output:0,cacheRead:0,cacheWrite:0,total:0}}})};}},ui:{setStatus:(...a)=>statuses.push(a)}};
  const control=installCompaction(pi,{compactPercent:percent,keepRecentTokens:1000});
  return {ctx,events,statuses,calls,control};
}
test('configured threshold uses actual Pi preparation and persists a canonical compaction draft without provider calls',{skip:!existsSync(sdk)},async()=>{
  const h=host();await h.events.get('session_start')({},h.ctx);
  assert.equal(JSON.parse(h.statuses.at(-1)[1]).error,null);
  const result=await h.events.get('turn_end')({outcome:'completed',entries:[]},h.ctx);
  assert.equal(result.entries[0].type,'compaction');
  assert.match(result.entries[0].summary,/Summary of the earlier task/);
  assert.ok(fixture.some(e=>e.id===result.entries[0].firstKeptEntryId));
  assert.equal(h.calls.length,1);assert.equal(h.calls[0].o.cacheRetention,'none');
  assert.equal(JSON.parse(h.statuses.at(-1)[1]).percent,70);
});
test('thresholds below configured percent cancel early Pi threshold; overflow is still summarized',{skip:!existsSync(sdk)},async()=>{
  const h=host(90);assert.equal(await h.events.get('turn_end')({outcome:'completed',entries:[]},h.ctx),undefined);
  assert.deepEqual(await h.events.get('session_before_compact')({reason:'threshold'},h.ctx),{cancel:true});
  const overflow=await h.events.get('session_before_compact')({reason:'overflow',branchEntries:fixture},h.ctx);
  assert.match(overflow.compaction.summary,/Summary/);
});
test('aborted turns never compact and invalid settings are rejected',{skip:!existsSync(sdk)},async()=>{
  const h=host();assert.equal(await h.events.get('turn_end')({outcome:'aborted'},h.ctx),undefined);
  assert.throws(()=>h.control.update({compactPercent:100,keepRecentTokens:1000},h.ctx),/Invalid/);
  assert.throws(()=>h.control.update({compactPercent:80,keepRecentTokens:-1},h.ctx),/Invalid/);
});
const M=1_000_000;
function limited(limits,{window=M,id='s1',created='2026-01-01T00:00:00Z',tokens=0}={}) {
  const events=new Map(),statuses=[];
  const ctx={model:{id:'big',provider:'local',contextWindow:window},getContextUsage:()=>({tokens,contextWindow:window}),sessionManager:{getSessionId:()=>id,getHeader:()=>({timestamp:created})},ui:{setStatus:(_k,v)=>statuses.push(JSON.parse(v))}};
  const control=installCompaction({on:(n,f)=>events.set(n,f)},{});
  control.update({compactPercent:85,keepRecentTokens:1000,compactLimits:limits},ctx);
  return {ctx,events,statuses,control,limit:()=>statuses.at(-1).limitTokens};
}
test('token limits apply by model window, model, chat and creation time; newest match wins',()=>{
  const all={tokens:600000};
  assert.equal(limited([all]).limit(),600000);
  assert.equal(limited([all],{window:600000}).limit(),null);
  assert.equal(limited([all],{window:200000}).limit(),null);
  assert.equal(limited([{tokens:980000}]).limit(),950000);
  assert.equal(limited([{tokens:400000,model:'local/other'}]).limit(),null);
  assert.equal(limited([{tokens:400000,model:'local/big'}]).limit(),400000);
  assert.equal(limited([all,{tokens:250000,session:'s1'}]).limit(),250000);
  assert.equal(limited([all,{tokens:250000,session:'s2'}]).limit(),600000);
  const future={tokens:400000,session:'s1',since:Date.parse('2026-06-01T00:00:00Z')};
  assert.equal(limited([future]).limit(),400000);
  assert.equal(limited([future],{id:'old'}).limit(),null);
  assert.equal(limited([future],{id:'new',created:'2026-07-01T00:00:00Z'}).limit(),400000);
  assert.equal(limited([all,{tokens:800000}],{window:700000}).limit(),600000);
});
test('token limits replace the percentage trigger and follow model changes',{skip:!existsSync(sdk)},async()=>{
  process.env.PUI_PI_SDK=sdk;
  const before=h=>h.events.get('session_before_compact')({reason:'threshold',branchEntries:[]},h.ctx);
  assert.deepEqual(await before(limited([{tokens:900000}],{tokens:880000})),{cancel:true});
  assert.notDeepEqual(await before(limited([{tokens:250000}],{tokens:260000})),{cancel:true});
  const h=limited([{tokens:600000}]);
  h.events.get('model_select')({model:{id:'small',provider:'local',contextWindow:200000}},h.ctx);
  assert.equal(h.limit(),null);
});
test('invalid token limits are rejected',()=>{
  for(const bad of [{tokens:99999},{tokens:10000001},{tokens:'600k'},{tokens:600000,model:1}]) assert.throws(()=>limited([bad]),/Invalid auto-compact/);
});
