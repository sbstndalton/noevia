'use strict';
const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {check,summary,fold}=require('./models-ini-guard.cjs');
const {createPresetStore}=require('./llamacpp-presets.cjs');
const GOOD='version = 1\n\n# note\n[*]\nsleep-idle-seconds = 1800\n\n[Q]\nmodel = /models/a.gguf\nctx-size = 81920\nsplit-mode = tensor\nenv.GGML_SYCL_ASYNC_H2D = 1\n';
test('a real-style file passes, CRLF too',()=>{assert.deepEqual(check(GOOD),[]);assert.deepEqual(check(''),[]);assert.deepEqual(check('[a]\r\nmodel = x\r\n'),[]);});
test('every shipped section file passes',()=>{const dir=path.join(__dirname,'..','..','deploy','models.d');if(!fs.existsSync(dir))return;for(const f of fs.readdirSync(dir).filter(f=>f.endsWith('.ini')))assert.deepEqual(check(fs.readFileSync(path.join(dir,f),'utf8')),[],f);});
test('duplicate section and duplicate key by alias',()=>{
  assert.deepEqual(check('[a]\nmodel = x\n[b]\nmodel = y\n[a]\nmodel = z\n'),[[5,'duplicate section [a] (first at line 1)']]);
  assert.deepEqual(check('[a]\nctx-size = 8192\nc = 4096\nLLAMA_ARG_CTX_SIZE = 1\nmodel = x\nmodel = y\n'),[[3,'duplicate key c = ctx-size (first at line 2)'],[4,'duplicate key LLAMA_ARG_CTX_SIZE = ctx-size (first at line 2)'],[6,'duplicate key model (first at line 5)']]);
  assert.deepEqual(check('[a]\nc = 1\n[b]\nc = 2\n'),[]);
});
test('malformed lines',()=>{
  assert.deepEqual(check('model = x\n'),[[1,'model outside a section']]);
  assert.deepEqual(check('version = 1\nversion = 2\n[a]\n'),[[2,'version outside a section']]);
  assert.deepEqual(check('[a]\nnot a line\n'),[[2,'not a section header or key = value']]);
  assert.deepEqual(check('[a b]\n'),[[1,'bad section name']]);
  assert.deepEqual(check('[a]\nbad key = 1\n'),[[2,'bad key']]);
  assert.deepEqual(check('[a]\nmodel =\n'),[[2,'empty value for model']]);
  assert.deepEqual(check('[a]\nmodel = x\x01y\n'),[[2,'control character']]);
  assert.equal(fold('ngl'),'n-gpu-layers');
});
test('review cases: m alias, header comment, BOM, double CR, names never echoed',()=>{
  assert.deepEqual(check('[a]\nmodel = x\nm = y\n'),[[3,'duplicate key m = model (first at line 2)']]);
  assert.deepEqual(check('[a] # note\nmodel = x\n'),[]);
  assert.deepEqual(check('[a] junk\n'),[[1,'unterminated section header']]);
  assert.deepEqual(check('\ufeffversion = 1\n[a]\n'),[[1,'control character']]);
  assert.deepEqual(check('[a]\nmodel = x\r\r\n'),[[2,'control character']]);
  assert.doesNotMatch(summary('[env.TOKEN = synthetic-secret]\n[env.TOKEN = synthetic-secret]\n'),/synthetic-secret/);
});
test('parity: first ] ends the name, C1 controls refused',()=>{
  assert.deepEqual(check('[a] # see [example]\nmodel = x\n'),[]);
  assert.deepEqual(check('[a]\nmodel=\u0085\n'),[[2,'control character']]);
});
test('an empty second spelling still counts as a duplicate',()=>{
  assert.ok(check('[a]\nctx-size = 1\nc =\n').some(([n,m])=>n===3&&m==='duplicate key c = ctx-size (first at line 2)'));
});
test('summary names lines, never values',()=>{assert.equal(summary(GOOD),null);const s=summary('[a]\nmodel = /secret/path.gguf\n[a]\n');assert.match(s,/duplicate section \[a\]/);assert.doesNotMatch(s,/secret/);});
test('the preset store refuses to write an unsound text and leaves the file and backups alone',async t=>{
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'ini-guard-'));t.after(()=>fs.rmSync(dir,{recursive:true,force:true}));
  const file=path.join(dir,'models.ini'),before='[a]\nmodel = /models/a.gguf\n';fs.writeFileSync(file,before);
  const store=createPresetStore(file),snap=store.snapshot();
  for(const text of ['[a]\nmodel = /models/a.gguf\n[a]\nmodel = /models/b.gguf\n','[a]\nctx-size = 1\nc = 2\n','model = x\n'])
    await assert.rejects(store.commit({baseRevision:snap.revision,text}),e=>e.status===422&&/nothing was written/.test(e.message));
  assert.equal(fs.readFileSync(file,'utf8'),before);
  assert.deepEqual(fs.readdirSync(dir),['models.ini']);
  await store.commit({baseRevision:snap.revision,text:'[a]\nmodel = /models/a.gguf\nparallel = 2\n'});
  assert.match(fs.readFileSync(file,'utf8'),/parallel = 2/);
});
