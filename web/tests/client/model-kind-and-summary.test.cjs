const srcPath = require('./src-path.cjs');
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),ts=require('typescript');
function load(file){const code=ts.transpileModule(fs.readFileSync(srcPath(file),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;const m={exports:{}};new Function('module','exports','require',code)(m,m.exports,require);return m.exports;}
// model-kind.ts imports ./model-system (#1179): hand it that module, loaded the same way.
const systemMod=load('model-system.ts');
const {isChatGenerationModel,splitChatSections}=(()=>{const file='model-kind.ts';const code=ts.transpileModule(fs.readFileSync(srcPath(file),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;const m={exports:{}};new Function('module','exports','require',code)(m,m.exports,(id)=>id==='./model-system'?systemMod:require(id));return m.exports;})();

test('prompt-suite picker keeps chat models and lists the rest as excluded (#206)',()=>{
  const installed=[{name:'chat-syn',labels:['vision']},{name:'vec-syn',labels:['embeddings']}];
  assert.deepEqual(splitChatSections(['chat-syn','vec-syn','nomic-embed-text-v1','qwen3-reranker-0.6b-q8_0','laya_multilingual_f16','other-chat'],installed),
    {chat:['chat-syn','other-chat'],excluded:['vec-syn','nomic-embed-text-v1','qwen3-reranker-0.6b-q8_0','laya_multilingual_f16']});
  assert.equal(isChatGenerationModel('x',['reranker']),false);
  assert.equal(isChatGenerationModel('x',[]),true);
});

// #1179: the explicit system kind from the models list decides; the name rule is a logged fallback.
test('Laya is recognised by the explicit system kind from the models list, not by its name (#1179)',()=>{
  const warnings=[];const realWarn=console.warn;console.warn=(text)=>warnings.push(String(text));
  try{
    systemMod.rememberSystemModels([{name:'routing-box',system:true},{name:'laya-named-chat',system:false},{name:'plain-chat'}]);
    assert.equal(systemMod.isSystemModel('routing-box'),true,'an explicit system kind (role laya in models.roles.json) marks Laya whatever its name');
    assert.equal(systemMod.isSystemModel('laya-named-chat'),false,'an explicit non-Laya kind beats the name');
    assert.equal(isChatGenerationModel('routing-box',[]),false);
    assert.equal(isChatGenerationModel('laya-named-chat',[]),true);
    assert.deepEqual(warnings,[],'no deprecation log while the list answers');
    assert.equal(systemMod.isSystemModel('laya_legacy'),true,'a name the list did not report falls back to the name rule');
    assert.equal(systemMod.isSystemModel('laya_legacy'),true);
    assert.equal(warnings.filter(w=>w.includes('laya_legacy')).length,1,'the fallback is logged once');
    assert.match(warnings.find(w=>w.includes('laya_legacy')),/models\.roles\.json/,'the log names the roles file');
    assert.ok(!warnings.some(w=>w.includes('role = laya')),'and never tells operators to add a key to models.ini');
    assert.equal(isChatGenerationModel('plain-chat',[]),true);
  }finally{console.warn=realWarn;systemMod.rememberSystemModels([]);}
});
