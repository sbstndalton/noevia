'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const {createFolderSyncTuning,PATH}=require('./rust-folder-sync-tuning.cjs');
const ON={NOEVIA_RUST_FOLDER_SYNC:'rust'};
async function ask({env=ON,method='POST',url=PATH,peer='127.0.0.1',headers={},body={},tuningActive=()=>false,readJson}={}){
 let result=null;const lines=[];
 const handle=createFolderSyncTuning({secret:'qa-secret',env,tuningActive,log:l=>lines.push(l),
  readJson:readJson||(async()=>body),json:(_r,status,b)=>{result={status,body:b};}});
 const handled=await handle({method,url,headers:{'x-noevia-store-token':'qa-secret',...headers},socket:{remoteAddress:peer}},{});
 return {handled,result,lines};
}
test('without the switch the path is not this bridge\'s',async()=>{
 for(const env of [{},{NOEVIA_RUST_FOLDER_SYNC:'1'},{NOEVIA_RUST_FOLDER_SYNC:'RUST'},{NOEVIA_RUST_FOLDER_SYNC:''}]){
  const r=await ask({env,tuningActive:()=>{throw Error('asked');}});assert.equal(r.handled,false);assert.equal(r.result,null);
 }
});
test('other paths pass, a query string does not',async()=>{
 for(const url of ['/internal/models/tuning-active/','/internal/models/tuning','/internal/models/tuning-activex'])assert.equal((await ask({url})).handled,false);
 assert.deepEqual((await ask({url:PATH+'?x=1'})).result,{status:200,body:{active:false}});
});
test('the answer is tuningActive() === true',async()=>{
 for(const [value,active] of [[true,true],[false,false],[undefined,false],[1,false],['true',false],[null,false]])
  assert.deepEqual((await ask({tuningActive:()=>value})).result,{status:200,body:{active}});
 assert.deepEqual((await ask({tuningActive:undefined})).result,{status:200,body:{active:false}});
});
test('a tuningActive that throws is 503 (busy for the front), logged without the error',async()=>{
 const r=await ask({tuningActive:()=>{throw Error('qa secret detail');}});
 assert.deepEqual(r.result,{status:503,body:{error:'Tuning state is unavailable.'}});
 assert.deepEqual(r.lines,['[model-folder-sync] tuning state unreadable']);
});
test('only the trusted front, by POST',async()=>{
 for(const input of [{peer:'192.0.2.1'},{headers:{'x-noevia-store-token':'wrong'}},{headers:{'x-noevia-store-token':undefined}},
  {headers:{'x-forwarded-for':''}},{headers:{'x-noevia-client-ip':''}},{method:'GET'},{method:'PUT'}]){
  const r=await ask({...input,tuningActive:()=>{throw Error('asked');}});assert.equal(r.handled,true);assert.deepEqual(r.result,{status:404,body:{error:'Not found'}});
 }
});
test('the question is exactly {}',async()=>{
 for(const body of [null,[],'x',5,{a:1},{active:true}])assert.deepEqual((await ask({body})).result,{status:400,body:{error:'Invalid tuning question.'}});
 assert.deepEqual((await ask({readJson:async()=>{throw Error('bad');}})).result,{status:400,body:{error:'invalid JSON'}});
});
test('index.cjs mounts the bridge over the manager\'s tuningActive',()=>{
 const src=require('node:fs').readFileSync(require('node:path').join(__dirname,'index.cjs'),'utf8');
 assert.match(src,/createFolderSyncTuning\(\{\s*secret: FRONT_SECRET, json, readJson, tuningActive: \(\) => modelManager\.tuningActive\?\.\(\),\s*\}\)/);
 assert.match(src,/if \(await folderSyncTuning\(req, res\)\) return;/);
});
