'use strict';
// Structural guard for a router models.ini: the same rules as rs/crates/llamacpp-presets guard.rs and
// deploy/tools/check-models-ini.py. Duplicate sections or keys (aliases count as one key), malformed lines,
// keys outside a section, bad names, empty values and control characters are refused. Values are never echoed.
const SECTION=/^[A-Za-z0-9_./:*-]{1,200}$/,KEY=/^[A-Za-z0-9_.-]{1,120}$/;
const GROUPS=[['ctx-size','c','LLAMA_ARG_CTX_SIZE'],['parallel','np','LLAMA_ARG_N_PARALLEL'],['n-gpu-layers','ngl','gpu-layers','LLAMA_ARG_N_GPU_LAYERS'],['cache-type-k','ctk','LLAMA_ARG_CACHE_TYPE_K'],['cache-type-v','ctv','LLAMA_ARG_CACHE_TYPE_V'],['flash-attn','fa','LLAMA_ARG_FLASH_ATTN'],['batch-size','b','LLAMA_ARG_BATCH'],['ubatch-size','ub','LLAMA_ARG_UBATCH'],['cache-ram','cram','LLAMA_ARG_CACHE_RAM'],['image-max-tokens','LLAMA_ARG_IMAGE_MAX_TOKENS'],['spec-type','LLAMA_ARG_SPEC_TYPE'],['spec-draft-n-max','LLAMA_ARG_SPEC_DRAFT_N_MAX'],['spec-draft-p-min','LLAMA_ARG_SPEC_DRAFT_P_MIN'],['top-k','LLAMA_ARG_TOP_K'],['n-cpu-moe','ncmoe','LLAMA_ARG_N_CPU_MOE'],['tensor-split','ts','LLAMA_ARG_TENSOR_SPLIT'],['main-gpu','mg','LLAMA_ARG_MAIN_GPU'],['split-mode','sm','LLAMA_ARG_SPLIT_MODE'],['threads','t','LLAMA_ARG_THREADS']];
const FOLD=new Map();for(const g of GROUPS)for(const a of g)FOLD.set(a,g[0]);
const fold=k=>k==='m'?'model':(FOLD.get(k)??k);
// [[line, message], ...]; empty when the text passes.
function check(text){
  const out=[],sections=new Map();let keys=null,inSection=false,seenVersion=false;
  String(text).split('\n').forEach((raw,i)=>{
    const n=i+1,line=raw.endsWith('\r')?raw.slice(0,-1):raw;
    if(/[\x00-\x08\x0a-\x1f\x7f-\x9f\ufeff]/.test(line)){out.push([n,'control character']);return;}
    const s=line.trim();
    if(!s||s[0]==='#'||s[0]===';')return;
    if(s[0]==='['){
      const close=s.indexOf(']'),tail=close>=0?s.slice(close+1).trim():null;
      if(tail===null||!(tail===''||tail[0]==='#'||tail[0]===';')){out.push([n,'unterminated section header']);inSection=false;return;}
      const name=s.slice(1,close).trim();
      keys=new Map();inSection=true;
      if(!SECTION.test(name)){out.push([n,'bad section name']);return;}
      if(sections.has(name))out.push([n,`duplicate section [${name}] (first at line ${sections.get(name)})`]);else sections.set(name,n);
      return;
    }
    const eq=s.indexOf('=');
    if(eq<0){out.push([n,'not a section header or key = value']);return;}
    const key=s.slice(0,eq).trim(),value=s.slice(eq+1).trim();
    if(!KEY.test(key)){out.push([n,'bad key']);return;}
    if(!value){
      out.push([n,`empty value for ${key}`]);
      if(inSection){const k=fold(key);if(keys.has(k))out.push([n,`duplicate key ${key}${k===key?'':' = '+k} (first at line ${keys.get(k)})`]);else keys.set(k,n);}
      return;
    }
    if(!inSection){
      if(key==='version'&&!seenVersion&&/^[0-9]{1,6}$/.test(value))seenVersion=true;else out.push([n,`${key} outside a section`]);
      return;
    }
    const k=fold(key);
    if(keys.has(k))out.push([n,`duplicate key ${key}${k===key?'':' = '+k} (first at line ${keys.get(k)})`]);else keys.set(k,n);
  });
  return out;
}
// One line for an error message: at most three problems, no file values.
function summary(text){
  const p=check(text);
  if(!p.length)return null;
  return p.slice(0,3).map(([n,m])=>`line ${n}: ${m}`).join('; ')+(p.length>3?`; and ${p.length-3} more`:'');
}
// Throws a 422 when the text is not a sound models.ini.
function assertSound(text){
  const s=summary(text);
  if(s)throw Object.assign(Error(`models.ini is invalid, nothing was written or reloaded: ${s}`),{status:422});
}
module.exports={check,summary,assertSound,fold};
