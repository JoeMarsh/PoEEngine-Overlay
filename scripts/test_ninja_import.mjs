// Fixture-only WebView tests. No network, clipboard or desktop access.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { deflateSync } from "node:zlib";
import { runInNewContext } from "node:vm";

const script = readFileSync(new URL("../src-tauri/src/ninja_sync.js", import.meta.url), "utf8");
const encoded = xml => deflateSync(Buffer.from(xml)).toString("base64url");
const build = (level, count = 80) => encoded('<PathOfBuilding2><Build level="' + level +
  '" /><Tree><Spec nodes="' + Array.from({length: count}, (_, n) => n).join(",") + '"/></Tree></PathOfBuilding2>');
const old = build(16), fresh = build(17);
const path = "/poe2/profile/example/league/character/Fixture";

function control(textContent) {
  return { textContent, getClientRects: () => [1], querySelector: () => null,
    getAttribute(key) { return this[key] ?? null; } };
}

function page({ html = old, hasRefresh = true, host = "poe.ninja", saved = false, fetch } = {}) {
  let now = 0, tick = () => {}, clicks = 0, firstFrame;
  const frame = new Promise(resolve => { firstFrame = resolve; });
  const refresh = control("Refresh character");
  refresh.click = () => { clicks++; };
  const buttons = hasRefresh ? [refresh] : [];
  const alerts = [], inputs = [], writes = [], titles = [], fields = [];
  const root = {innerHTML: html};
  const location = {protocol: "https:", hostname: host, origin:"https://" + host, pathname: path};
  const window = {};
  window.top = window;
  const context = {
    Blob, DecompressionStream, TextDecoder, atob, window, location, fetch, AbortSignal,
    Date: {now: () => now}, getComputedStyle: () => ({}),
    sessionStorage: {getItem: () => saved ? "fixture" : null, setItem() {}},
    document: {
      execCommand(command) { writes.push(command); },
      body: {}, readyState: "complete", documentElement: root, getElementById: () => ({}),
      querySelectorAll(selector) {
        if (selector.startsWith("input")) return inputs;
        if (selector.startsWith("[role")) return alerts;
        if (selector.startsWith("span")) return fields;
        return buttons;
      },
      set title(value) {
        titles.push(value);
        if (value.startsWith("PE_POB:")) firstFrame();
      },
    },
    navigator: { clipboard: { async writeText(value) { writes.push(value); }, async write(items) { writes.push(items); } } },
    setTimeout(fn) { fn(); },
    setInterval(fn) { tick = fn; }, clearInterval() {},
  };
  runInNewContext("(" + script + ")(params)", {...context,params:{nonce:"fixture",path}});
  return { refresh, root, buttons, alerts, inputs, fields, writes, location, frame, document: context.document,
    clipboard: context.navigator.clipboard, clicks: () => clicks, shown: () => titles.includes("PE_SHOW:fixture"),
    async at(t) { now = t; await tick(); },
    result() {
      const parts = [];
      for (const t of titles) {
        const match = /^PE_POB:fixture:(\d+)\/(\d+):(.*)$/.exec(t);
        if (match) parts[Number(match[1])] = match[3];
      }
      return parts.join("");
    }
  };
}

test("refresh once, wait for the spinner and settled export, then send all frames", async () => {
  const p = page();
  await p.at(300);
  assert.equal(p.clicks(), 0);
  await p.at(900);
  p.refresh["aria-busy"] = "true";
  p.root.innerHTML = build(18, 2000);
  await p.at(1300);
  assert.equal(p.result(), "");
  p.refresh["aria-busy"] = "false";
  await p.at(1600);
  assert.equal(p.result(), "");
  await p.at(2400);
  await p.at(4000);
  assert.equal(p.result(), "fresh|" + p.root.innerHTML);
  assert.equal(p.clicks(), 1);
  assert.equal(p.shown(), false);
});

test("accept a changed code or last-fetched marker, and wait for an in-flight refresh", async () => {
  for (const signal of ["code","timestamp","in-flight"]) {
    const p = page();
    if (signal === "in-flight") p.refresh["aria-busy"] = "true";
    const field = {textContent:"Last fetched", children:[], parentElement:{textContent:"Last fetched 6 min ago"}};
    p.fields.push(field);
    await p.at(900);
    if (signal === "code") p.root.innerHTML = fresh;
    if (signal === "timestamp") field.parentElement.textContent = "Last fetched just now";
    p.refresh["aria-busy"] = "false";
    await p.at(1500);
    await p.at(2300);
    assert.equal(p.result(), "fresh|" + p.root.innerHTML);
    assert.equal(p.clicks(), signal === "in-flight" ? 0 : 1);
  }
});

test("respect cooldown and never click twice after navigation", async () => {
  for (const reason of ["timer","disabled","alert","navigation"]) {
    const p = page({saved:reason === "navigation"});
    if (reason === "timer") p.refresh.textContent = "Refresh character in 2 minutes";
    if (reason === "disabled") p.refresh.disabled = true;
    if (reason === "alert") p.alerts.push(control("Wait 30 seconds before refreshing"));
    await p.at(3000);
    assert.equal(p.clicks(),0);
    assert.equal(p.result(), (reason === "navigation" ? "snapshot|" : "cooldown|") + old);
  }
});

test("a refresh replaced by Refresh cooldown can sync a button-only export", async () => {
  const p = page({html:""});
  let copy;
  p.buttons.push({...control("Copy PoB code"),click(){copy = p.clipboard.writeText(fresh);}});
  await p.at(900);
  assert.equal(p.clicks(),1);
  p.refresh.textContent = "Refresh cooldown48s";
  p.refresh.disabled = true;
  await p.at(1500);
  await p.at(5000);
  await p.at(14000);
  await copy;
  assert.equal(p.result(),"cooldown|" + fresh);
  assert.deepEqual(p.writes,[]);
  assert.equal(p.clicks(),1);
});

test("an existing cooldown wins over an unrelated login link", async () => {
  const p = page();
  p.buttons.push(control("Log in"));
  p.refresh.textContent = "Refresh cooldown 48s";
  await p.at(3000);
  assert.equal(p.result(),"cooldown|" + old);
  assert.equal(p.clicks(),0);
  assert.equal(p.shown(),false);
});

test("failed or unconfirmed refresh never reports the pre-click export as fresh", async () => {
  for (const error of [true,false]) {
    const p = page();
    await p.at(900);
    if (error) p.alerts.push(control("Failed to refresh character"));
    await p.at(error ? 1200 : 14000);
    assert.equal(p.result(),"failed|");
    assert.equal(p.clicks(),1);
  }
});

test("if refresh fails, the user can still explicitly choose the displayed export", async () => {
  for (const error of [true,false]) {
    const p = page();
    p.buttons.push({...control("Copy PoB code"),click(){assert.fail("no automatic fallback");}});
    await p.at(900);
    if (error) p.alerts.push(control("Failed to refresh character"));
    await p.at(error ? 1200 : 14000);
    await p.at(16000);
    assert.ok(p.shown());
    assert.equal(p.result(),"");
    await p.clipboard.writeText(old);
    assert.equal(p.result(),"manual|" + old);
    assert.deepEqual(p.writes,[old]);
  }
});

test("show sign-in when required, resume after login and ignore a different character", async () => {
  const p = page({hasRefresh:false});
  p.buttons.push(control("Sign in"));
  await p.at(3000);
  assert.ok(p.shown());
  assert.equal(p.result(),"");
  p.buttons.splice(0,1,p.refresh);
  await p.at(4000);
  assert.equal(p.clicks(),1);
  p.location.pathname += "Other";
  p.root.innerHTML = fresh;
  await p.at(5000);
  assert.equal(p.result(),"");
  const other = page({host:"example.com"});
  await other.at(5000);
  assert.equal(other.clicks(),0);
});

test("wait for a late button and support raw, named, element and pobb.in exports", async () => {
  const late = page({hasRefresh:false});
  await late.at(1400);
  assert.equal(late.result(),"");
  late.buttons.push(late.refresh);
  await late.at(1800);
  assert.equal(late.clicks(),1);
  for (const html of [old,JSON.stringify({pobCode:old}),"", "https://pobb.in/fixture"]) {
    const p = page({hasRefresh:false,html});
    if (!html) p.inputs.push({...control(old),tagName:"TEXTAREA"});
    await p.at(2900);
    assert.equal(p.result(),"snapshot|" + (html.startsWith("https") ? html : old));
  }
});

test("reject ambiguous, invalid, oversized and unrelated exports", async () => {
  for (const html of [old + " " + fresh, "eN" + "a".repeat(220),
    encoded('<PathOfBuilding2><Build level="20"/>' + "x".repeat(4000001) + '</PathOfBuilding2>'),
    encoded("x".repeat(500000))]) {
    const p = page({html,hasRefresh:false});
    await p.at(3000);
    await p.at(16000);
    assert.equal(p.result(), html.startsWith(old) ? "ambiguous|" : "unavailable|");
    assert.equal(p.shown(), false);
  }
});

test("button-only export capture keeps the clipboard intact, explicit copy still works", async () => {
  const p = page({html:"",hasRefresh:false});
  let copy;
  p.buttons.push({...control("Copy PoB"),click(){copy = p.clipboard.writeText(old);}});
  await p.at(3000);
  await copy;
  assert.equal(p.result(),"snapshot|" + old);
  assert.deepEqual(p.writes,[]);
  const manual = page({html:"",hasRefresh:false});
  manual.buttons.push(control("Sign in"));
  await manual.at(3300);
  assert.ok(manual.shown());
  await manual.clipboard.writeText(fresh);
  assert.equal(manual.result(),"manual|" + fresh);
  assert.deepEqual(manual.writes,[fresh]);
});

test("signed-in cooldown retries a late export once without another refresh or manual input", async () => {
  const p = page();
  let attempts = 0, copied;
  const button = {...control("icon"), "aria-label":"Copy PoB code", click() { attempts++; }};
  p.buttons.push(button);
  await p.at(900);
  p.refresh.textContent = "Refresh cooldown42s";
  p.refresh.disabled = true;
  await p.at(4800);
  assert.equal(attempts,1);
  assert.equal(p.result(),""); // ignore pre-refresh markup
  await p.at(7300);
  assert.ok(p.shown());
  p.buttons[1] = {...control("Copy PoB code"), click() { attempts++; copied = p.clipboard.writeText(fresh); }};
  await p.at(9100);
  await copied;
  assert.equal(p.result(),"cooldown|" + fresh);
  assert.equal(attempts,2);
  assert.equal(p.clicks(),1);
  assert.deepEqual(p.writes,[]);
});

test("accept outgoing ClipboardItem or legacy selection from a nested label without writing", {timeout:3000}, async () => {
  const code = encoded('<PathOfBuilding2 version="2"><Build\n level="18" className="Warrior"/></PathOfBuilding2>');
  for (const mode of ["item","textarea","span"]) {
    const p = page({html:"",hasRefresh:false});
    let captured;
    const button = {...control("Copy PoB code"), click() {
      if (mode === "item") {
        captured = p.clipboard.write([{types:["text/plain"], async getType() {return new Blob([code]);}}]);
      } else {
        if (mode === "textarea") p.document.activeElement = {matches:()=>true,value:code,selectionStart:0,selectionEnd:code.length};
        else p.document.getSelection = () => code;
        p.document.execCommand("copy");
      }
    }};
    p.buttons.push(button,{...control("Copy PoB code"),closest:()=>button});
    await p.at(3000);
    await captured;
    await p.frame;
    assert.equal(p.result(),"snapshot|" + code);
    assert.deepEqual(p.writes,[]);
  }
});

test("resolve only a matching same-origin export, never launch Open in PoB", async () => {
  for (const href of ["pob2://poeninja/Test-01","https://poe.ninja/poe2/pob/Test-01",
    "https://other.invalid/poe2/pob/Test-01","pob2://poeninja/../Test-01"]) {
    const requests = [];
    const p = page({hasRefresh:false,html:"",fetch:async (url,options) => {
      requests.push([url,options.mode,options.credentials,options.redirect]);
      return new Response(fresh);
    }});
    p.buttons.push({...control("Open in PoB"),href,click(){assert.fail("external handler");}});
    await p.at(3000);
    if (href.includes("..") || href.includes("other")) {
      assert.deepEqual(requests,[]);
      assert.equal(p.result(),"");
    } else {
      assert.deepEqual(requests,[["https://poe.ninja/poe2/pob/raw/Test-01","same-origin","omit","error"]]);
      assert.equal(p.result(),"snapshot|" + fresh);
    }
  }
});

test("bounded retries reject unusable outgoing text and never export from a changed route", async () => {
  for (const mode of ["empty","invalid","navigation"]) {
    const p = page({html:"",hasRefresh:false});
    let attempts = 0;
    p.buttons.push({...control("Copy PoB code"),click() {
      attempts++;
      if (mode === "invalid") p.clipboard.writeText("bad");
      if (mode === "navigation") {
        p.clipboard.writeText(fresh);
        p.location.pathname += "Other";
      }
    }});
    for (const t of [3000,6000,7400,12000,17000]) await p.at(t);
    assert.equal(attempts,mode === "navigation" ? 1 : 2);
    assert.equal(p.result(),mode === "invalid" ? "invalid|" : mode === "empty" ? "no_output|" : "");
    assert.deepEqual(p.writes,[]);
  }
});

test("reject ambiguous links, stale responses and oversized raw exports", async () => {
  for (const mode of ["ambiguous","changed","oversized","offline"]) {
    let requests = 0;
    const p = page({html:"",hasRefresh:false,fetch:async () => {
      requests++;
      if (mode === "changed") p.location.pathname += "Other";
      if (mode === "offline") throw Error("offline");
      return new Response(mode === "oversized" ? fresh + " ".repeat(153581) : fresh);
    }});
    p.buttons.push({...control("Open in PoB"),href:"pob2://poeninja/Test-01"});
    if (mode === "ambiguous") p.buttons.push({...control("Open in PoB"),href:"pob2://poeninja/Test-02"});
    await p.at(3000);
    await p.at(4400);
    await p.at(16000);
    assert.equal(requests,mode === "ambiguous" ? 0 : 1);
    assert.equal(p.result(),mode === "ambiguous" ? "ambiguous|" : mode === "changed" ? "" : "unavailable|");
    assert.deepEqual(p.writes,[]);
  }
});

test("recognize a clickable wrapper with an icon and direct label, skip unrelated controls", async () => {
  const p = page({hasRefresh:false,html:""});
  let captured;
  const div = {...control("iconCopy PoB code"),innerText:"Copy PoB code",matches:s=>s==="div,span",
    childNodes:[{nodeType:1},{nodeType:3,nodeValue:"Copy PoB code"}],
    click(){captured = p.clipboard.writeText(fresh);}};
  p.buttons.push(div,{...control("Copy account name"),click(){assert.fail("wrong control");}},
    {...control("Copy PoB code"),getClientRects:()=>[],click(){assert.fail("hidden copy");}});
  await p.at(3000);
  await captured;
  assert.equal(p.result(),"snapshot|" + fresh);
  assert.deepEqual(p.writes,[]);
});
