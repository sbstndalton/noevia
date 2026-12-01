const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm'),ts=require('typescript');
const code=ts.transpileModule(fs.readFileSync(path.join(__dirname,'../../src/shared/memory-edit.ts'),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
const ex={};vm.runInNewContext(code,{exports:ex});
test('Enter commits a memory line only outside IME composition',()=>{
 assert.equal(ex.isCommitKey('Enter',false),true);
 assert.equal(ex.isCommitKey('Enter',true),false);
 assert.equal(ex.isCommitKey('a',false),false);
});
test('an emptied edit asks before forgetting; a real edit is normalised',()=>{
 assert.deepEqual({...ex.editOutcome('   \n ')},{kind:'confirm-forget'});
 assert.deepEqual({...ex.editOutcome('  I keep   bees ')},{kind:'save',text:'I keep bees'});
});
