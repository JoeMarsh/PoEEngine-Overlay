// Disposable Chromium. No installation, registry access or live trade traffic.
const {chromium} = require("../.local/node_modules/playwright-core");
const {spawn} = require("node:child_process");
const fs = require("node:fs"), path = require("node:path"), assert = require("node:assert/strict");
const dir = path.resolve(".local");
const text = name => fs.readFileSync(path.join(dir,name),"utf8");
const {batch,cases} = JSON.parse(text("items.json"));
const exe = process.env.LAB_CHROME || path.join(process.env.USERPROFILE,"AppData/Local/ms-playwright/chromium-1234/chrome-win64/chrome.exe");
const mode = process.argv[2] || "native";
const native = mode === "native";
const shared = mode === "shared";
const children = new Set();
const host = () => {
  const child = spawn("python",["-I","lab/host.py","--native"],{windowsHide:true,stdio:["pipe","pipe","inherit"]});
  children.add(child);
  let buffer=Buffer.alloc(0);
  const pending=[];
  child.stdout.on("data",b=>{
    buffer=Buffer.concat([buffer,b]);
    while(buffer.length>=4 && buffer.length>=4+buffer.readUInt32LE()) {
      const n=buffer.readUInt32LE();
      pending.shift()(JSON.parse(buffer.subarray(4,4+n)));
      buffer=buffer.subarray(4+n);
    }
  });
  child.on("exit",()=>{children.delete(child); for (const resolve of pending) resolve({reset:true});});
  const run = q=>new Promise(resolve=>{
    pending.push(resolve);
    const data=Buffer.from(JSON.stringify(q)), len=Buffer.alloc(4);
    len.writeUInt32LE(data.length);
    child.stdin.write(Buffer.concat([len,data]));
  });
  run.close=()=>child.stdin.end();
  return run;
};

async function relay(sw) {
  // Replace only Chrome's OS port in this disposable service worker. Actual binary frames
  // and Preview processes run as usual. This avoids installing a native host or extension.
  await sw.evaluate(()=>{
    let wake;
    const queue=[], ports=[];
    globalThis.receive=() => queue.length ? queue.shift() : new Promise(resolve=>wake=resolve);
    chrome.runtime.connectNative=()=>{
      const index=ports.length;
      const port={
        onMessage:{addListener:fn=>port.reply=fn}, onDisconnect:{addListener:fn=>port.end=fn},
        postMessage:q=>{if(wake){wake({index,q});wake=null;}else queue.push({index,q});},
        disconnect:()=>{port.closed=true;port.postMessage(null);}
      };
      ports.push(port);
      return port;
    };
    globalThis.deliver=({index,result})=>{if (!ports[index].closed) ports[index].reply(result);};
  });
  const hosts=[];
  while(true) {
    const {index,q}=await sw.evaluate(()=>receive());
    if (!q) { hosts[index]?.close(); continue; }
    hosts[index] ??= host();
    hosts[index](q).then(result=>sw.evaluate(arg=>deliver(arg),{index,result})).catch(()=>{});
  }
}

async function trade(ctx) {
  const sw = ctx.serviceWorkers()[0] || await ctx.waitForEvent("serviceworker");
  const base = "chrome-extension://"+new URL(sw.url()).host;
  console.log(sw.url());
  await new Promise(resolve=>setTimeout(resolve,500));
  if (native) relay(sw).catch(()=>{});
  await sw.evaluate(()=>{
    const send = chrome.runtime.sendMessage.bind(chrome.runtime);
    globalThis.labLog=[];
    chrome.runtime.sendMessage=async (...args)=>{
      const r=await send(...args);
      if(args[0].previewRequest) labLog.push({ms:performance.now(),r,item:args[0].previewRequest.item});
      return r;
    };
    const connect = chrome.runtime.connectNative?.bind(chrome.runtime);
    if(connect) chrome.runtime.connectNative=name=>{
      const port=connect(name);
      const listen=port.onMessage.addListener.bind(port.onMessage);
      const post=port.postMessage.bind(port);
      let item;
      port.postMessage=q=>{item=q.item;post(q);};
      port.onMessage.addListener=fn=>listen(r=>{labLog.push({ms:performance.now(),r,item});fn(r);});
      return port;
    };
  });
  if (shared) {
    const child=rustPipe("POB_TEST_SERVER");
    const port=await new Promise((resolve,reject)=>{
      child.once("exit",()=>reject(Error("Rust exited")));
      require("node:readline").createInterface({input:child.stdout}).on("line",line=>{
        if(line.includes("@server ")) resolve(Number(line.split("@server ")[1]));
      });
    });
    const check = (token,origin)=>fetch("http://127.0.0.1:"+port+"/v1/compare",{
      method:"POST",headers:{Origin:origin,"X-PoEEngine-Token":token},body:'{"digest":"wrong"}'
    });
    assert.equal((await check("wrong",base)).status,403);
    assert.equal((await check("test-only","https://example.invalid")).status,403);
    assert.equal((await check("test-only",base)).status,409);
    const pair = await ctx.newPage();
    await pair.goto(base+"/src/popup.html");
    await pair.locator("details").filter({hasText:"optional Overlay connection"}).locator("summary").click();
    const settings = pair.locator("details").filter({hasText:"optional Overlay connection"});
    await settings.locator('input[type="number"]').fill(String(port));
    await settings.locator('input[type="password"]').fill("test-only");
    await settings.getByRole("button",{name:"Use Overlay"}).click();
    await settings.locator("small").filter({hasText:"Matching builds"}).waitFor({timeout:5000});
    await pair.close();
    await sw.evaluate(async port=>{
      const {pobLink} = await chrome.storage.session.get("pobLink");
      if (pobLink?.port!==port || pobLink?.token!=="test-only") throw Error("Pairing failed");
      const original=globalThis.fetch;
      globalThis.fetch=async (url,args)=>{
        const res=await original(url,args);
        if(String(url).endsWith("/v1/compare") && res.ok) {
          const {item}=JSON.parse(args.body);
          labLog.push({ms:performance.now(),shared:true,item,r:await res.clone().json()});
        }
        return res;
      };
    },port);
  }
  const popup=await ctx.newPage();
  await popup.goto(base+"/src/popup.html");
  const load=async name=>popup.evaluate(async xml=>{
    const t=performance.now();
    const r=await chrome.runtime.sendMessage({type:"IMPORT_BUILD",input:xml});
    if(!r.ok) throw Error(r.error);
    return performance.now()-t;
  },text(name+".xml"));
  const importMs=await load("attack");
  console.log("import",importMs);
  const rust=await popup.evaluate(async batch=>{
    const times=[];
    for (let i=0;i<21;i++) {
      const listings=batch.slice(0,50).map((text,id)=>({id:"row"+id,item:{extended:{text:btoa(text)}}}));
      const then=performance.now();
      const r=await chrome.runtime.sendMessage({type:"EVAL_ITEMS_BATCH",listings});
      if(r.count!==50||!Object.values(r.results).every(v=>v.ok)) throw Error("Rust batch failed");
      times.push([r.totalMs,performance.now()-then,r.simMs]);
    }
    return times;
  },batch);
  const page=await ctx.newPage();
  page.on("pageerror",e=>console.error(e.message));
  page.on("console",m=>{if(m.type()==="error") console.error(m.text().slice(0,200));});
  await page.goto("https://www.pathofexile.com/trade2/search/poe2/Standard/lab");
  await page.waitForSelector("#pe-trade-copilot");
  const send=async(items,scroll=0,prefix="r")=>page.evaluate(({items,scroll,prefix})=>{
    const set=document.querySelector(".resultset");
    if(set.childElementCount!==items.length) set.innerHTML=items.map((_,i)=>'<div class="row" data-id="'+prefix+i+'" style="height:135px"><div class="middle"></div></div>').join("");
    window.scrollTo(0,scroll);
    const payload=items.map((item,i)=>({id:prefix+i, item:{name:"Storm Torc",typeLine:"Gold Amulet",frameType:2,extended:{text:btoa(unescape(encodeURIComponent(item)))}},listing:{price:{amount:1,currency:"divine"}}}));
    const start=performance.now(), seen={}, rust={}, visible=[];
    const initial=new Set(set.querySelectorAll(".pe-strip-row"));
    const obs=new MutationObserver(()=>{
      for(const row of set.children) {
        const id=row.dataset.id;
        if(initial.has(row.querySelector(".pe-strip-row"))) continue;
        const pill=row.querySelector(".pe-preview");
        const ms=performance.now()-start;
        if(row.querySelector(".pe-strip-row") && !rust[id]) rust[id]=ms;
        if(pill && (pill.textContent.startsWith("PoB2") || pill.textContent==="Estimate") && !seen[id]) {
          seen[id]=ms;
          const box=row.getBoundingClientRect();
          if(box.bottom>0 && box.top<innerHeight) visible.push(ms);
        }
      }
    });
    obs.observe(set,{childList:true,subtree:true,characterData:true});
    window.postMessage({source:"poe-engine-trade-intercept",type:"POE_ENGINE_TRADE_FETCH",items:payload},location.origin);
    return new Promise(resolve=>{
      function check(){
        if(Object.keys(seen).length===items.length || performance.now()-start>65000){
          obs.disconnect();
          resolve({seen,rust,visible,first:set.querySelector(".pe-preview")?.outerHTML,frame:performance.now()-start});
        } else requestAnimationFrame(check);
      }
      requestAnimationFrame(check);
    });
  },{items,scroll,prefix});
  const runs=[];
  const batches=Array.from({length:9},(_,i)=>batch.slice((i%3)*50,(i%3+1)*50).map(s=>s.replace("+30%", "+"+(22+i)+"%")));
  batches.push(batches.at(-1));
  for(const [i,items] of batches.entries()){
    const result=await send(items, i===1?4200:0);
    runs.push(result);
    const log=await sw.evaluate(()=>labLog);
    console.log("batch",i, Object.keys(result.seen).length, Object.entries(result.seen)[0], result.frame,result.first,log.length);
    fs.writeFileSync(path.join(dir,mode+".json"), JSON.stringify({importMs, runs, log}));
    if (!log.length || log[0].r?.error || !log[0].r?.base) {console.log(log[0]);throw Error("worker unavailable");}
    if (shared) assert.ok(log.every(e=>e.shared),"unexpected browser fallback");
    assert.equal(await page.locator(".pe-preview").filter({hasText:"PoB2"}).count(),50);
    if (i===0) await page.screenshot({path:path.join(dir,mode+".png")});
    assert.equal(Object.keys(result.seen).length,50);
  }
  const fixtureRuns={};
  for (const name of ["attack","spell","minion"]) {
    await page.evaluate(()=>document.querySelector(".resultset").replaceChildren());
    if(shared && name!=="attack") continue;
    if(name!=="attack") {
      const previous=await sw.evaluate(()=>labLog.length);
      await load(name);
      const count = native ? 2 : 1;
      for(let j=0;j<600 && await sw.evaluate(()=>labLog.length)<previous+count;j++) await page.waitForTimeout(100);
      await page.waitForTimeout(100);
    }
    const start=await sw.evaluate(()=>labLog.length);
    fixtureRuns[name]=await send(Object.values(cases).slice(0,7),0,name);
    const details=await sw.evaluate(start=>labLog.slice(start),start);
    fixtureRuns[name].results=details;
    console.log(name,details.length,fixtureRuns[name].first);
    assert.equal(details.length,7);
    const ref=JSON.parse(text("reference.json"))[name].cases;
    for (const [label,item] of Object.entries(cases).slice(0,7)) {
      const {heapBytes,lane,...actual}=details.find(d=>d.item===item).r;
      assert.deepEqual(actual,ref[label]);
      const id=name+Object.keys(cases).indexOf(label);
      const dom=await page.locator('[data-id="'+id+'"] .pe-strip-row').evaluate(row=>({
        slot:row.querySelector(".pe-preview").title.split(" · ")[0],
        metrics:Array.from(row.querySelectorAll("strong")).slice(0,3).map(e=>parseFloat(e.textContent)),
        sim:Boolean(row.querySelector('[class*="pe-pill-sim"]')),
      }));
      const after=actual.changes.find(c=>c.slot===dom.slot).after;
      const d=100*(after.FullDPS/actual.base.FullDPS-1),e=100*(after.TotalEHP/actual.base.TotalEHP-1);
      assert.ok(dom.sim && [.65*d+.35*e,d,e].every((v,i)=>Math.abs(v-dom.metrics[i])<.05001),JSON.stringify({name,label,dom,d,e}));
    }
  }
  const rings=[];
  for(let i=0;i<3;i++) {
    const list=batch.slice(0,50).map((_,j)=>cases.dual.replace("+80 to", "+"+(j+30)+" to")+"\n+"+(26+i)+"% to Fire Resistance");
    const r=await send(list,0,"rings");
    assert.match(r.first,/Ring [12]/);
    rings.push(r);
  }
  fs.writeFileSync(path.join(dir,mode+".json"),JSON.stringify({importMs,runs,rust,rings,fixtureRuns,log:await sw.evaluate(()=>labLog)}));
  const sorted = await page.evaluate(()=>{
    const select=document.querySelector("#peSortSelect");
    select.value="ehp";
    select.dispatchEvent(new Event("change"));
    return Array.from(document.querySelectorAll(".resultset .row"),row=>
      parseFloat(row.querySelector(".pe-pill-metrics strong:last-child").textContent));
  });
  assert.equal(sorted.length,50);
  assert.ok(sorted.every((n,i)=>i===0 || sorted[i-1]>=n));
  if (!native) {
    const quick = await popup.evaluate(async ({candidateItemText,custom})=>{
      const ask=async equippedItemText=>(await chrome.runtime.sendMessage({
        type:"EVAL_SINGLE_ITEM", candidateItemText, equippedItemText
      })).result;
      return [await ask(""), await ask(custom)];
    },{candidateItemText:cases.dual,custom:cases.rare});
    assert.equal(quick[0]?.pobMetric,"FullDPS");
    assert.ok(quick[0].combatSim && !quick[1].pobMetric);
    const bad=await send([cases.missing,cases.unknown],0,"bad");
    assert.match(bad.first,/Estimate/);
    console.log("Quick, custom and unsupported checks passed");
  }
}
function rustPipe(role) {
  const deps=path.resolve("src-tauri/target/release/deps");
  const binary=fs.readdirSync(deps).filter(f=>/^poe2_overlay_lib-.*\.exe$/.test(f))
    .map(f=>path.join(deps,f)).sort((a,b)=>fs.statSync(b).mtimeMs-fs.statSync(a).mtimeMs)[0];
  const child=spawn(binary,["overlay_bench","--ignored","--nocapture"],{
    env:{...process.env,[role]:"1",POE2_POB_LAB:"1"},windowsHide:true,stdio:["pipe","pipe","inherit"]
  });
  children.add(child);
  return child;
}
async function overlay(ctx) {
  const child=rustPipe("POB_TEST_PIPE");
  const pending=[];
  require("node:readline").createInterface({input:child.stdout}).on("line",line=>{
    if(line.includes("@result ")) pending.shift()(JSON.parse(line.split("@result ")[1]));
  });
  const page=await ctx.newPage();
  page.on("pageerror",e=>console.error(e.message));
  await page.setViewportSize({width:460,height:680});
  await page.exposeFunction("request",q=>new Promise(resolve=>{
    pending.push(resolve);
    child.stdin.write(JSON.stringify(q)+"\n");
  }));
  const {profile,settings}=JSON.parse(text("overlay.json"));
  await page.addInitScript(({profile,settings,campaign})=>{
    window.fetch=async url=>{
      if(url!=="campaign.json") throw Error("Unexpected request");
      return {json:async()=>campaign};
    };
    window.__TAURI__={core:{invoke:async (method,params)=>{
      if(method==="get_overlay_state") return {previewEnabled:true,profiles:[profile],activeBuildId:profile.id,
        settings,weakestSlots:[],guides:[],templateCount:0};
      if(method==="preview_loot_filter") return {buildBases:[],characterBases:["Gold Ring"],similarCount:2,
        skipped:[],text:"Show\n  BaseType \"Gold Ring\"",fileStem:"Fixture"};
      if(method==="check_clipboard_now") {
        const verdict=await request({item:window.fixture});
        verdict.layer1Active.buildId=profile.id;
        return verdict;
      }
      if(method==="preview_swap") {
        const r=await request({preview:true,item:params.item});
        const v=r.verdict.layer1Active;
        v.buildId=profile.id;
        const a=r.changes.find(c=>c.slot===v.matchedSlot).after;
        const dps=100*(a.FullDPS/r.base.FullDPS-1), ehp=100*(a.TotalEHP/r.base.TotalEHP-1);
        if(!v.combatSim || Math.abs(v.compositePct-(.65*dps+.35*ehp))>1e-6) throw Error("Wrong score or missing simulation");
        return r;
      }
    }}};
  },{profile:{...profile,pobCode:""},settings,campaign:JSON.parse(fs.readFileSync("ui/campaign.json","utf8"))});
  await page.goto(require("node:url").pathToFileURL(path.resolve("ui/index.html")).href);
  await page.locator("#campaign-list input").first().waitFor({state:"attached",timeout:5000});
  await page.evaluate(()=>{
    document.querySelector("#btn-mode-campaign").click();
    if (!document.querySelector("#campaign-list").textContent.trim()) throw Error("Empty campaign");
    document.querySelector("#btn-mode-hub").click();
    document.querySelector("#hub-tab-filter").click();
  });
  await page.locator("#filter-result:not([hidden])").waitFor({state:"attached",timeout:5000});
  assert.match(await page.locator("#filter-warning").textContent(),/highlights and sounds/);
  assert.equal(await page.locator("#filter-hide").isChecked(),false);
  await page.evaluate(()=>document.querySelector("#btn-mode-card").click());
  const samples=await page.evaluate(async items=>{
    const results=[];
    for (const item of items) {
      window.fixture=item;
      const el=document.getElementById("pob-preview");
      const start=performance.now();
      const pair=await new Promise((resolve,reject)=>{
        let fast;
        const timer=setTimeout(()=>reject(Error("Timeout "+el.textContent+" "+document.getElementById("latency-pill").textContent)),18000);
        const obs=new MutationObserver(()=>{
          if(el.textContent.includes("checking")) fast=performance.now()-start;
          if(el.textContent.includes("PoB2 ·")) {
            const exact=performance.now()-start;
            obs.disconnect();
            clearTimeout(timer);
            requestAnimationFrame(()=>resolve({fast,exact,frame:performance.now()-start}));
          }
        });
        obs.observe(el,{childList:true});
        document.getElementById("btn-check-clip").click();
      });
      if (!results.length) document.getElementById("btn-pin-compare").click();
      if (results.length===1 && !document.getElementById("compare-grid").textContent.includes("PoB2"))
        throw Error("Pin did not retain confirmed score");
      results.push(pair);
    }
    return results;
  },batch.slice(0,51));
  fs.writeFileSync(path.join(dir,"overlay-ui.json"),JSON.stringify(samples));
  await page.screenshot({path:path.join(dir,"overlay.png")});
  console.log(samples[0], samples.at(-1));
  child.stdin.end();
}
async function main(){
  let ext=path.resolve("../PoEEngine-Trade/dist/"+(native?"pob-native":"pob-lab"));
  if(shared) {
    // Pre-grant only the optional loopback origin in this isolated test copy.
    // The OS grant prompt cannot be exercised in unattended Chromium.
    const dest=path.join(dir,"shared-test");
    fs.cpSync(ext,dest,{recursive:true});
    const manifest=JSON.parse(fs.readFileSync(path.join(dest,"manifest.json")));
    assert.deepEqual(manifest.optional_host_permissions,["http://127.0.0.1/*"]);
    manifest.host_permissions.push(...manifest.optional_host_permissions);
    delete manifest.optional_host_permissions;
    fs.writeFileSync(path.join(dest,"manifest.json"),JSON.stringify(manifest));
    ext=dest;
  }
  const ctx=await chromium.launchPersistentContext("",{executablePath:exe,headless:true,
    args:["--disable-background-networking","--disable-extensions-except="+ext,"--load-extension="+ext,"--no-first-run","--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"]});
  try {
    await ctx.route("https://**/*",route=>route.fulfill({contentType:"text/html",body:'<!doctype html><div class="resultset"></div>'}));
    if(mode==="overlay") await overlay(ctx); else await trade(ctx);
  } finally {await ctx.close();}
}
main().catch(e=>{console.error(e);process.exitCode=1;}).finally(()=>{for(const child of children)child.kill();});
