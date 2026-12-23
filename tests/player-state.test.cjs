const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const vm=require('node:vm');
const source=fs.readFileSync('web/app.js','utf8');
const functions=source.slice(source.indexOf('function progressKey('),source.indexOf('async function toggle('));
function setup(api){
 const S={book:{id:1},books:[],progress:{sentence:2,offset:1.5,voice:'bf_emma',speed:1.5,footnotes:false},lastSaved:null,saveQueue:Promise.resolve()};
 const ctx={S,api,hasClip:()=>false,audio:{getAttribute:()=>null},toast:()=>{},Date,JSON,Promise};vm.createContext(ctx);vm.runInContext(functions,ctx);return ctx;
}
test('an unchanged paused client does not overwrite another device',async()=>{
 let calls=0;const c=setup(async()=>{calls++});c.S.lastSaved=c.progressKey(1,c.S.progress);await c.save();assert.equal(calls,0);
});
test('local changes are persisted in capture order',async()=>{
 const writes=[];const c=setup(async(_path,p)=>{await new Promise(r=>setTimeout(r,p.sentence===2?30:1));writes.push(p.sentence)});
 const first=c.save();c.S.progress={...c.S.progress,sentence:3,offset:0};const second=c.save();await Promise.all([first,second]);assert.deepEqual(writes,[2,3]);assert.equal(c.S.progress.sentence,3);assert.equal(c.S.progress.offset,0);
});
test('a failed save remains dirty and retries',async()=>{
 let calls=0;const c=setup(async()=>{if(++calls===1)throw Error('offline')});await c.save();assert.equal(c.S.lastSaved,null);await c.save();assert.equal(calls,2);assert.equal(c.S.lastSaved,c.progressKey(1,c.S.progress));
});
