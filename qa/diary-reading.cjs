// Synthetic saved record plus real incremental SSE; never accesses production.
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const assert=require('node:assert/strict');const {navClick}=require('./nav.cjs');
const {createFixture}=require('./diary-fixture.cjs');
(async()=>{
 const fixture=createFixture(31252);await fixture.listen();const browser=await chromium.launch({headless:true,...(process.env.QA_CHROME_PATH?{executablePath:process.env.QA_CHROME_PATH}:{channel:'chrome'})});
 try {
  const page=await browser.newPage({viewport:{width:1440,height:950},timezoneId:'America/New_York'});
  const today=new Date().toLocaleDateString('en-CA',{timeZone:'America/New_York'});
  await page.route('**/api/diary/today?**',route=>route.fulfill({json:{todayLog:`## ${today}\n\nSynthetic saved summary`,standingSections:{}}}));
  await page.goto('http://localhost:31252');await navClick(page,'Diary');
  const send=async()=>{await page.locator('#diary-draft').fill('long synthetic');await page.getByRole('button',{name:'Send diary message'}).click();};
  for(const width of [1440,375]){
   await page.setViewportSize({width,height:950});await send();
   await page.waitForFunction(()=>document.querySelector('.diary-conversation')?.textContent.includes('paragraph 12.'));
   const scroll=page.locator('.diary-content-scroll');
   assert.equal(await page.locator('.diary-saved-record').getAttribute('open'),null);
   assert.equal(await page.getByText('Synthetic saved summary',{exact:true}).isVisible(),false);
   assert.ok(await scroll.evaluate(el=>el.scrollTop>0));
   const dock=await page.locator('.diary-composer-dock').boundingBox();
   await scroll.hover();
   // A wheel that lands in the same few ms as a pin-to-bottom write for a streamed chunk may be dropped by the browser
   // (suspected: the write cancels its scroll animation, noevia#2906). It failed this way on a loaded runner on main's
   // code too (run 43671104646), while the pull request's head passes it alone: a reader who sees nothing move scrolls
   // again, so the script does, a few times and only while the reply is still streaming (the later checks need chunks).
   const atTop=()=>document.querySelector('.diary-content-scroll').scrollTop===0;
   const busy=()=>page.locator('.diary-conversation').getAttribute('aria-busy');
   let attempts=0,reached=false;
   while(!reached&&attempts<4&&await busy()==='true'){
    attempts++;await page.mouse.wheel(0,-100000);
    reached=await page.waitForFunction(atTop,null,{timeout:400}).then(()=>true,()=>false);
   }
   if(!reached){const state=await scroll.evaluate(el=>({top:el.scrollTop,height:el.scrollHeight,client:el.clientHeight}));throw new Error(`the wheel never reached the top of the reading view after ${attempts} tries: `+JSON.stringify({...state,busy:await busy()}));}
   if(attempts>1)console.log(`note: ${width}px took ${attempts} wheel tries`);
   assert.equal(await busy(),'true','the scroll-up checks need the reply still streaming');
   const current=await page.locator('.diary-conversation').innerText();
   await page.waitForFunction(previous=>{const c=document.querySelector('.diary-conversation');return c.textContent.length>previous.length+1000||c.getAttribute('aria-busy')==='false';},current);
   assert.equal(await busy(),'true','the reply ended before the scroll-up check had chunks to watch');
   assert.equal(await scroll.evaluate(el=>el.scrollTop),0,'new tokens must not move a reader who scrolled up');
   assert.deepEqual(await page.locator('.diary-composer-dock').boundingBox(),dock,'composer must stay in place');
   assert.ok(dock.y+dock.height<=950);
   await scroll.evaluate(el=>{el.scrollTop=el.scrollHeight;el.dispatchEvent(new Event('scroll'));});
   await page.waitForFunction(()=>document.querySelector('.diary-conversation').getAttribute('aria-busy')==='false');
   assert.ok(await scroll.evaluate(el=>el.scrollHeight-el.clientHeight-el.scrollTop<48),'following resumes at bottom');
   await page.locator('.diary-saved-record summary').click();await page.getByText('Synthetic saved summary',{exact:true}).waitFor();
   await page.locator('.diary-saved-record summary').click();
   if(process.env.QA_SCREENSHOTS)await page.screenshot({path:`${process.env.QA_SCREENSHOTS}/diary-reading-${width}.png`});
  }
  console.log('PASS saved summary disclosure, streaming scroll opt-out/resume and stationary composer at desktop/mobile widths');
 }finally{await browser.close();await fixture.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
