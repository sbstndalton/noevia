'use strict';
const {trustedFront}=require('./trusted-front.cjs');
// NOEVIA_RUST_FOLDER_SYNC=rust: the front scans the models folder (noevia-rs bins/noevia-server folder_sync.rs) and
// defers a scan while this process tunes, as model-folder-sync.cjs's isBusy did here. This process's
// modelManager.tuningActive() is the only place that sees its own calibrator and auto-tuner (and its local
// maintenance hold), so the front asks it on every scan: POST /internal/models/tuning-active with {} answers
// {active: true|false}. Without the switch the path is not this bridge's (Core runs its own sync, nobody asks).
const PATH='/internal/models/tuning-active';
const SWITCH='NOEVIA_RUST_FOLDER_SYNC';
function createFolderSyncTuning({secret,json,readJson,env=process.env,tuningActive,log=message=>console.warn(message)}) {
  return async function handle(req,res) {
    if(String(req.url||'').split('?')[0]!==PATH||env[SWITCH]!=='rust')return false;
    if(req.method!=='POST'||!trustedFront(req,secret)||Object.hasOwn(req.headers,'x-forwarded-for')||Object.hasOwn(req.headers,'x-noevia-client-ip')){json(res,404,{error:'Not found'});return true;}
    let ask;try{ask=await readJson(req,4096);}catch{json(res,400,{error:'invalid JSON'});return true;}
    if(!ask||typeof ask!=='object'||Array.isArray(ask)||Object.keys(ask).length!==0){json(res,400,{error:'Invalid tuning question.'});return true;}
    // A tuningActive that throws cannot say it is free: 503, which the front reads as busy.
    let active;try{active=tuningActive?.()===true;}catch{log('[model-folder-sync] tuning state unreadable');json(res,503,{error:'Tuning state is unavailable.'});return true;}
    json(res,200,{active});
    return true;
  };
}
module.exports={createFolderSyncTuning,PATH,SWITCH};
