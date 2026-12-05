const srcPath = require('./src-path.cjs');
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),ts=require('typescript');
function load(file){const code=ts.transpileModule(fs.readFileSync(srcPath(file),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;const m={exports:{}};new Function('module','exports','require',code)(m,m.exports,require);return m.exports;}
// model-kind.ts imports ./model-system (#1179): hand it that module, loaded the same way.
const systemMod=load('model-system.ts');
const {isChatGenerationModel,splitChatSections}=(()=>{const file='model-kind.ts';const code=ts.transpileModule(fs.readFileSync(srcPath(file),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;const m={exports:{}};new Function('module','exports','require',code)(m,m.exports,(id)=>id==='./model-system'?systemMod:require(id));return m.exports;})();

test('prompt-suite picker keeps chat models and lists the rest as excluded (#206)',()=>{
  const installed=[{name:'chat-syn',labels:['vision']},{name:'vec-syn',labels:['embeddings']},{name:'decision_multilingual_f16',labels:[],system:true}];
  assert.deepEqual(splitChatSections(['chat-syn','vec-syn','embed-text-v1','synth3-reranker-0.6b-q8_0','decision_multilingual_f16','other-chat'],installed),
    {chat:['chat-syn','other-chat'],excluded:['vec-syn','embed-text-v1','synth3-reranker-0.6b-q8_0','decision_multilingual_f16']});
  assert.equal(isChatGenerationModel('x',['reranker']),false);
  assert.equal(isChatGenerationModel('x',[]),true);
});

// #1179: the server's explicit system kind decides which model is the system (decision) model; a name never does.
test('the system decision model is recognised by the explicit system kind from the models list, never by its name (#1179)',()=>{
  const warnings=[];const realWarn=console.warn;console.warn=(text)=>warnings.push(String(text));
  try{
    systemMod.rememberSystemModels([{name:'routing-box',system:true},{name:'decision-named-chat',system:false},{name:'plain-chat'}]);
    assert.equal(systemMod.isSystemModel('routing-box'),true,'an explicit system kind marks the system model whatever its name');
    assert.equal(systemMod.isSystemModel('decision-named-chat'),false,'an explicit non-system kind is a chat model');
    assert.equal(isChatGenerationModel('routing-box',[]),false);
    assert.equal(isChatGenerationModel('decision-named-chat',[]),true);
    for(const oldName of ['laya_legacy','laya','kev-router'])
      assert.equal(systemMod.isSystemModel(oldName),false,`${oldName}: a name the list did not mark is not a system model`);
    assert.deepEqual(warnings,[],'no name-rule log any more');
    assert.equal(isChatGenerationModel('plain-chat',[]),true);
  }finally{console.warn=realWarn;systemMod.rememberSystemModels([]);}
});
