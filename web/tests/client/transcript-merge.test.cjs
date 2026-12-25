const test=require('node:test'),assert=require('node:assert/strict'),fs=require('node:fs'),path=require('node:path'),vm=require('node:vm'),ts=require('typescript');
const m={};vm.runInNewContext(ts.transpileModule(fs.readFileSync(path.join(__dirname,'../../src/shared/transcript-merge.ts'),'utf8'),{compilerOptions:{module:ts.ModuleKind.CommonJS}}).outputText,{exports:m});
const u=(c)=>({role:'user',content:c}),a=(c)=>({role:'assistant',content:c});
test('a newer copy that extends the other wins without duplication',()=>{
 assert.deepEqual([...m.mergeTranscripts([u('q')],[u('q'),a('x')]).map(x=>x.content)],['q','x']);
 assert.deepEqual([...m.mergeTranscripts([u('q'),a('x')],[u('q')]).map(x=>x.content)],['q','x']);
});
test('diverged copies keep the shared start, then the other device’s turns, then ours',()=>{
 const theirs=[u('q'),a('laptop answer'),u('laptop follow-up')];
 const ours=[u('q'),a('phone answer')];
 assert.deepEqual([...m.mergeTranscripts(theirs,ours).map(x=>x.content)],['q','laptop answer','laptop follow-up','phone answer']);
});
test('identical copies merge to themselves',()=>{
 const same=[u('q'),a('x')];assert.equal(m.mergeTranscripts(same,same.map(x=>({...x}))).length,2);
});
const roles=(t)=>t.map(x=>x.role).join(',');
test('two answers to the same question keep one, so roles still alternate',()=>{
 const out=m.mergeTranscripts([u('q'),a('short')],[u('q'),a('a longer answer')]);
 assert.equal(roles(out),'user,assistant');assert.equal(out[1].content,'a longer answer');
 const tie=m.mergeTranscripts([u('q'),a('theirs')],[u('q'),a('oursxx')]);assert.equal(tie[1].content,'oursxx');
 const theirsLonger=m.mergeTranscripts([u('q'),a('the much longer answer')],[u('q'),a('x'),u('next')]);
 assert.deepEqual([...theirsLonger.map(x=>x.content)],['q','the much longer answer','next']);
});
test('when the other device went further, its answer stays and every user turn survives',()=>{
 const out=m.mergeTranscripts([u('q'),a('laptop'),u('q2'),a('laptop 2')],[u('q'),a('phone'),u('q3')]);
 assert.equal(roles(out),'user,assistant,user,assistant,user');
 assert.deepEqual([...out.map(x=>x.content)],['q','laptop','q2','laptop 2','q3']);
});
test('#1784: the server-kept interrupted copy never replaces the reply this tab stopped or finished',()=>{
 // Core #679 keeps the reply when the client goes away and keeps observing the engine after Stop, so its copy is longer.
 const server={role:'assistant',content:'partial answer and the words after Stop',interrupted:true};
 const stopped=m.mergeTranscripts([u('q'),server],[u('q'),{role:'assistant',content:'partial answer',stopped:true}]);
 assert.equal(stopped.length,2);assert.equal(stopped[1].content,'partial answer');assert.equal(stopped[1].stopped,true);assert.equal(stopped[1].interrupted,undefined);
 // A reply this tab finished cleanly (no error, not a failure record) is settled here and wins as well.
 const finished=m.mergeTranscripts([u('q'),server],[u('q'),{role:'assistant',content:'short finished answer'}]);assert.equal(finished[1].content,'short finished answer');assert.equal(finished[1].interrupted,undefined);
 // Two server-kept copies (or none) still keep the longer one.
 const both=m.mergeTranscripts([u('q'),server],[u('q'),{...server,content:'partial'}]);assert.equal(both[1].content,server.content);
});
test('#1784 review: a copy cut short by a dropped connection loses to the longer server copy',()=>{
 const server={role:'assistant',content:'the complete answer the server kept after the connection dropped',interrupted:true};
 const failed=m.mergeTranscripts([u('q'),server],[u('q'),{role:'assistant',content:'the complete',error:true,failure:'The connection was lost.'}]);
 assert.equal(failed[1].content,server.content,'an errored copy does not beat the server copy');assert.equal(failed[1].interrupted,true);
 const record={role:'assistant',content:'',toolCalls:[{name:'project_create_file',status:'done',applied:true}],paused:{reason:'stopped',applied:1}};
 const rec=m.mergeTranscripts([u('q'),server],[u('q'),record]);
 assert.equal(rec[1].content,server.content,'the bare changes record of a cut-off reply does not beat the server copy');
 // A person's Stop still wins even with empty text beside a pause.
 const stoppedRecord=m.mergeTranscripts([u('q'),server],[u('q'),{...record,stopped:true}]);assert.equal(stoppedRecord[1].stopped,true);
});
const texts=(t)=>[...t.map(x=>x.content)];
const chat=(line)=>line.split(' ').map((c,i)=>(i%2?a:u)(c));
// What a save does once it knows that the chat has an archive (chat-streams.ts runTranscriptSave).
const aligned=(theirs,ours)=>m.mergeTranscripts(theirs,m.fromServerStart(theirs,ours));
test('#4581: a server copy whose oldest messages were archived is followed by what only this tab has',()=>{
 const whole=chat('q1 a1 q2 a2 q3 a3'),ours=[...whole,u('new')];
 assert.deepEqual(texts(aligned(whole.slice(2),ours)),['q2','a2','q3','a3','new']);
 assert.deepEqual(texts(aligned(whole.slice(3),ours)),['a2','q3','a3','new'],'the server copy may start with a reply');
 assert.deepEqual(texts(aligned([...whole.slice(3),u('laptop'),a('laptop answer')],ours)),['a2','q3','a3','laptop','laptop answer','new'],'the other device wrote on after the archiving');
 // This tab was loaded after an earlier archiving, so its own copy starts with a reply; that reply is archived by now.
 assert.deepEqual(texts(aligned(whole.slice(3),ours.slice(1))),['a2','q3','a3','new']);
});
test('#4581: repeated messages where the archiving cut do not hide where the server copy begins',()=>{
 const whole=chat('ok Done. ok Done. ok Done. x y'),ours=[...whole,u('new')];
 for(const cut of [2,4]) assert.deepEqual(texts(aligned(whole.slice(cut),ours)),[...texts(whole.slice(cut)),'new'],`cut ${cut}`);
 const pair=chat('ok Done.');assert.equal(m.fromServerStart(pair,whole),whole,'the earliest place on a tie');
 assert.equal(m.fromServerStart(chat('p1 r1'),whole),whole,'nothing in common');
});
test('#4581: the answers and versions of a shared turn are joined where the shortened copy holds it',()=>{
 const turn=(answer,version)=>({...u('q2'),answers:[{content:answer},{content:'a2'}],answer:1,branches:[{content:version},{content:'q2'}],branch:1});
 const out=aligned([turn('laptop answer','laptop version'),a('a2')],[u('q1'),a('a1'),turn('phone answer','phone version'),a('a2'),u('new')]);
 assert.deepEqual(texts(out),['q2','a2','new']);
 assert.deepEqual(texts(out[0].answers).sort(),['a2','laptop answer','phone answer']);
 assert.deepEqual(texts(out[0].branches).sort(),['laptop version','phone version','q2']);
});
test('#4581: a turn edited elsewhere to a text this tab holds later is no archiving: every turn is kept',()=>{
 const dated=(line,from)=>chat(line).map((x,i)=>x.role==='user'?{...x,at:from+i}:x);
 const cases=[
  ['q2 R','q1 a1 q2 a2 new','q2 R q1 a1 q2 a2 new',0], // the first question edited; R is its new reply
  ['ok Done. x R','ok Done. ok Done. x longer new','ok Done. x R ok Done. x longer new',2], // a later question edited
  ['thanks R','q1 a1 unsaved-q unsaved-a thanks','thanks R q1 a1 unsaved-q unsaved-a thanks',0], // turns of this tab that were never saved
 ];
 for(const [theirs,ours,kept,alike] of cases){
  assert.equal(texts(m.mergeTranscripts(chat(theirs),chat(ours))).join(' '),kept,'the merge alone');
  // The edited turn was sent later than any turn of this tab; the turns before it are the same ones.
  const stored=dated(theirs,1).map((x,i)=>i>=alike&&x.at?{...x,at:900}:x);
  assert.equal(texts(aligned(stored,dated(ours,1))).join(' '),kept,'aligned, by the time each message was sent');
 }
});
const va=(...t)=>t.map(content=>({content}));
const plain=(x)=>JSON.parse(JSON.stringify(x));
test('#4639: the pointer of a merged turn names the answer that is shown, and no answer is dropped',()=>{
 const long='a long old answer';
 const cases=[
  ['the other device regenerated a shorter one',[{...u('q'),answers:va(long,'new'),answer:1},a('new')],[u('q'),a(long),u('next')],[long,'new'],long],
  ['a reply the server appended',[{...u('q'),answers:va(long),answer:1},a('new')],[u('q'),a(long),u('next')],[long,'new'],long],
  ['this tab regenerated, the other one went on',[u('q'),a(long),u('e'),a('re')],[{...u('q'),answers:va(long),answer:1},a('new'),u('next')],[long,'new'],long],
  ['this tab asked for a new answer that has not come yet',[u('q'),a(long)],[{...u('q'),answers:va(long),answer:1}],[long],long],
  ['a re-run with the same text',[{...u('q'),branches:[{content:'q',tail:[a(long)]},{content:'q',tail:[a('new')]}],branch:1},a('new')],[u('q'),a(long),u('next')],[long,'new'],long],
  ['another answer chosen here, a message without a reply there',[{...u('q'),answers:va(long,'new'),answer:1},a('new'),u('e')],[{...u('q'),answers:va(long,'new'),answer:0},a(long),u('next')],[long,'new'],'new'],
  ['two devices regenerated',[{...u('q'),answers:va(long,'laptop'),answer:1},a('laptop')],[{...u('q'),answers:va(long,'phone one'),answer:1},a('phone one')],[long,'laptop','phone one'],'phone one'],
 ];
 for(const [what,theirs,ours,answers,shown] of cases){
  const out=plain(m.mergeTranscripts(theirs,ours));
  assert.deepEqual(texts(out.slice(1)).filter(c=>answers.includes(c)),[shown],`${what}: no answer under another message`);
  assert.deepEqual(out[0].answers.map(x=>x.content).sort(),[...answers].sort(),what);
  assert.equal(out[1].content,shown,what);assert.equal(out[0].answers[out[0].answer].content,shown,what);
 }
});
test('#4639: a failed, empty or cut-off copy of the shown reply is no answer of its own',()=>{
 const q={...u('q'),answers:va('old'),answer:1};
 for(const left of [{...a('par'),failure:'Lost.'},a(''),{...a('partial answer and more'),interrupted:true}]){
  const out=plain(m.mergeTranscripts([q,left],[q,{...a('partial answer'),stopped:true}]));
  assert.equal(out[1].content,'partial answer');assert.deepEqual(out[0].answers.map(x=>x.content),['old']);assert.equal(out[0].answer,1);
 }
});
test('#4638: folding a held merge: replies, new answers and edits land where they belong, once',()=>{
 const fold=(merged,ours,current,live)=>texts(plain(m.foldDeferredMerge({merged,ours},current,live))).join(' ');
 const before=chat('q a'),ours=[...before,u('mine')];
 const merged=[...before,u('E'),a('rE'),u('mine')];
 assert.equal(fold(merged,ours,[...ours,a('r'),u('next')]),'q a E rE mine r next');
 assert.equal(fold([...merged,a('r')],ours,[...ours,a('r')]),'q a E rE mine r','the server has the reply already');
 assert.equal(fold([...ours,u('E')],ours,[...ours,a('r')]),'q a mine r E','newer turns behind the message');
 // The first message was edited, or answered anew, after its reply was queued.
 const answered=[...ours,a('r')],held=[...merged,a('r')];
 assert.equal(fold(held,answered,[...before,u('mine, edited'),a('r2')]),'q a E rE mine, edited r2');
 const again={...u('mine'),answers:va('r'),answer:1};
 const out=plain(m.foldDeferredMerge({merged:held,ours:answered},[...before,again,a('r2')]));
 assert.deepEqual(texts(out),['q','a','E','rE','mine','r2']);assert.deepEqual(texts(out[4].answers),['r']);assert.equal(out[4].answer,1);
 // A reply still being written stays, also when an earlier turn changed.
 const live=a('');
 assert.equal(fold([...before,u('E'),a('rE')],before,[u('q, edited'),live],live),'q a E rE q, edited ');
 assert.equal(fold([...merged,a('r')],ours,[...ours,live],live),'q a E rE mine ','not the server\'s copy of it: its text is still coming');
 // The first message is answered anew while the other device has gone on behind it.
 const anew={...u('q'),answers:va('a'),answer:1};
 assert.equal(fold([...before,u('E'),a('rE')],before,[anew,live],live),'q  E rE');
 assert.equal(fold([...before,u('E')],before,[anew,a('a2')]),'q a2 E');
 assert.equal(fold([...before,u('E')],before,[anew]),'q a E','its reply has not come yet');
});
test('#4581: the server copy is matched by a message of the person, and no message it may never have had is left out',()=>{
 const ours=chat('q1 Done. q2 a2 x');
 assert.equal(m.fromServerStart([a('Done.'),u('E')],ours),ours,'a reply alone says little');
 assert.deepEqual(texts(m.fromServerStart(chat('q2 a2'),ours)),['q2','a2','x']);
 assert.equal(m.fromServerStart(chat('q2 a2'),ours,(e)=>e.content!=='q1'),ours);
 assert.deepEqual(texts(m.fromServerStart([a('Done.'),u('E')],ours,()=>true)),['Done.','q2','a2','x']);
});
