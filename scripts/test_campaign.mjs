// Run with node --test scripts/test_campaign.mjs. No game or Tauri required.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const ui = name => readFileSync(new URL("../ui/" + name, import.meta.url), "utf8");
const data = JSON.parse(ui("campaign.json"));
const script = ui("campaign.js");

test("the campaign catalog covers all six acts and each objective counts once", () => {
  const { zones, objectives } = data;
  assert.equal(new Set(objectives.map(task => task.id)).size, objectives.length);
  for (const task of objectives) {
    assert.match(task.id, /^[a-z-]+$/);
    assert.match(task.zones[0], /^G[1-6]_/);
    for (const id of task.zones) {
      assert.ok(zones[id], id);
      if (id.startsWith("G")) assert.equal(id[1], task.zones[0][1]);
    }
    assert.ok(task.reward && task.action);
  }
  for (let act = 1; act <= 6; act++) {
    const tasks = objectives.filter(task => task.zones[0].startsWith(`G${act}_`));
    assert.equal(tasks.filter(t => t.reward === "+2 Weapon Set Passive Points").length, 2);
  }
  const skulls = objectives.filter(t => t.reward.endsWith(" Spirit"));
  assert.equal(skulls.reduce((total, task) => total + parseInt(task.reward), 0), 100);
});

function setup(storage = new Map()) {
  const nodes = {};
  const $ = id => nodes[id] ??= {
    checked: id === "campaign-follow",
    addEventListener(type, cb) { this[type] = cb; },
    querySelector() { return { focus() {} }; },
    insertAdjacentHTML(_, html) { this.innerHTML = html + this.innerHTML; },
  };
  const localStorage = {
    getItem: key => storage.get(key),
    setItem: (key, value) => storage.set(key, value),
  };
  const review = $("campaign-review");
  review.showModal = () => { review.open = true; };
  review.close = () => { review.open = false; };
  const options = $("campaign-options");
  let inputs;
  Object.defineProperty(options, "innerHTML", {
    set(html) {
      inputs = Array.from(html.matchAll(/<input type="checkbox" value="([^"]+)" (checked)?/g),
        ([, value, checked]) => ({ value, checked: Boolean(checked) }));
    },
  });
  options.querySelectorAll = selector => inputs.filter(input => selector === "input" || input.checked);
  const window = {};
  vm.runInNewContext(script, { window, localStorage });
  const campaign = window.createCampaign(data, $, String);
  return {
    $,
    visit: (currentArea, build, league, rewards, logged) =>
      campaign.update({ currentArea, watching: true }, build, league, rewards, logged),
    list: () => $("campaign-list").innerHTML,
    check: (value, checked) => $("campaign-list").change({ target: { value, checked } }),
  };
}

test("each area shows the correct act with all related tasks first", () => {
  const { visit, list, $ } = setup();
  for (const [id, name] of Object.entries(data.zones)) {
    visit(name);
    const act = id.startsWith("G") ? id[1] : "4";
    assert.ok($("campaign-acts").innerHTML.includes(`data-act="${act}" aria-pressed="true"`), id);
    const first = list().split("</section>")[0];
    assert.ok(first.includes(name + " <small>Last zone"), id);
    for (const task of data.objectives) {
      const related = task.zones.some(zone => data.zones[zone] === name);
      assert.equal(first.includes(`value="${task.id}"`), related, id + " " + task.id);
    }
  }
});

test("linked zones share progress across sessions, separately for guest and each build", () => {
  const storage = new Map();
  const a = setup(storage);
  a.visit("Keth", "first");
  assert.match(a.list(), /Keth <small>Last zone/);
  assert.equal(a.list().match(/value="ancient-vows"/g).length, 1);
  a.check("ancient-vows", true);
  const b = setup(storage);
  b.visit("Bone Pits", "first");
  assert.match(b.list(), /The Bone Pits <small>Last zone/);
  assert.match(b.list(), /value="ancient-vows" checked/);
  b.$("campaign-hide").checked = true;
  b.$("campaign-hide").change();
  assert.doesNotMatch(b.list(), /ancient-vows/);
  for (const build of ["second", undefined]) {
    b.visit("Valley of the Titans", build);
    assert.match(b.list(), /ancient-vows/);
    assert.match(b.$("campaign-total").textContent, /^0\//);
  }
  b.visit("Keth", "first");
  b.$("campaign-hide").checked = false;
  b.$("campaign-hide").change();
  b.check("ancient-vows", false);
  assert.match(b.$("campaign-total").textContent, /^0\//);
});

test("manual act selection holds until following resumes, including zones without rewards", () => {
  const { visit, list, $, check } = setup();
  visit("Jiquani’s Machinarium");
  assert.match(list(), /Blackjaw/);
  $("campaign-acts").click({ target: { closest: () => ({ dataset: { act: "6" } }) } });
  visit("The Grelwood");
  assert.match(list(), /Oriana/);
  check("oriana", true);
  check("beast", true);
  assert.match(list(), /Act 6 complete/);
  $("campaign-follow").checked = true;
  $("campaign-follow").change();
  assert.match(list(), /No unlocks listed here/);
  assert.match(list(), /Clearfell/);
  visit("Deserted Post");
  assert.match(list(), /Deserted Post <small>Last zone/);
  visit("MapSavannah");
  assert.doesNotMatch(list(), /<small>Last zone/);
  assert.match($("campaign-status").textContent, /No campaign match/);
});

test("league-specific unlocks follow the selected league and missing logs allow browsing", () => {
  const { visit, list, $ } = setup();
  visit("", "build", "Standard");
  assert.match($("campaign-status").textContent, /Waiting/);
  assert.doesNotMatch(list(), /blood-basin/);
  visit("", "build", "Hardcore Conquerors of Wraeclast");
  assert.match(list(), /blood-basin/);
});

test("imported checks merge with existing progress and manual corrections survive refresh", () => {
  const storage = new Map([["campaign:v1:build:a", '["lute"]']]);
  const a = setup(storage);
  const rewards = ["winter-wolf", "gembloom", "candlemass"];
  a.visit("Clearfell", "a", "Standard", rewards);
  assert.match(a.list(), /value="winter-wolf" checked/);
  assert.match(a.list(), /value="lute" checked/);
  assert.match(a.$("campaign-total").textContent, /^4\//);
  assert.equal(a.list().match(/>Imported</g).length, 3);
  a.check("winter-wolf", false);
  a.check("crowbell", true);
  const b = setup(storage);
  b.visit("Clearfell", "a", "Standard", rewards);
  assert.doesNotMatch(b.list(), /value="winter-wolf" checked/);
  assert.match(b.list(), /Unchecked here/);
  assert.match(b.list(), /value="crowbell" checked/);
  assert.match(b.list(), /value="lute" checked/);
  b.visit("Clearfell", "a", "Standard", [...rewards, "garukhan"]);
  assert.match(b.$("campaign-total").textContent, /^5\//);
  b.check("winter-wolf", true);
  assert.match(b.$("campaign-total").textContent, /^6\//);
  b.visit("Clearfell", "a", "Standard", []);
  assert.match(b.$("campaign-total").textContent, /^2\//);
  assert.doesNotMatch(b.list(), /value="winter-wolf" checked/);
});

test("automatic checks respect filters and cannot leak across builds or into guest mode", () => {
  const { visit, list, $ } = setup();
  visit("Clearfell", "a", "Standard", ["winter-wolf"]);
  $("campaign-hide").checked = true;
  $("campaign-hide").change();
  assert.doesNotMatch(list(), /winter-wolf/);
  visit("Clearfell", "b", "Standard", null);
  assert.match(list(), /winter-wolf/);
  assert.match($("campaign-total").textContent, /^0\//);
  visit("Clearfell", undefined, "Standard", ["winter-wolf"]);
  assert.match($("campaign-total").textContent, /^0\//);
});

test("live awards update in place, count once, and respect manual corrections after reload", () => {
  const storage = new Map();
  const a = setup(storage);
  const visit = (app, logged) => app.visit("Hunting Grounds", "a", "Standard", ["gembloom"], logged);
  visit(a, []);
  a.$("campaign-hide").checked = true;
  a.$("campaign-hide").change();
  visit(a, ["crowbell", "gembloom", "crowbell"]);
  assert.match(a.$("campaign-total").textContent, /^2\//);
  assert.doesNotMatch(a.list(), /value="crowbell"/);
  a.$("campaign-hide").checked = false;
  a.$("campaign-hide").change();
  assert.match(a.list(), /value="crowbell" checked/);
  assert.match(a.list(), />Client\.txt</);
  a.check("crowbell", false);
  const b = setup(storage);
  visit(b, ["crowbell", "gembloom"]);
  assert.doesNotMatch(b.list(), /value="crowbell" checked/);
  assert.match(b.$("campaign-total").textContent, /^1\//);
  b.visit("Hunting Grounds", "b", "Standard", [], []);
  assert.match(b.$("campaign-total").textContent, /^0\//);
  assert.doesNotMatch(b.list(), /Unchecked here/);
  b.visit("Hunting Grounds", "", "Standard", [], ["crowbell"]);
  assert.match(b.list(), /value="crowbell" checked/);
});

test("refresh confirms logged stat rewards without relabelling books or losing evidence", () => {
  const { visit, list, $, check } = setup();
  const refresh = rewards => visit("Freythorn", "a", "Standard", rewards, ["crowbell", "gembloom"]);
  refresh([]);
  assert.equal(list().match(/>Client\.txt</g).length, 2);
  refresh(["gembloom"]);
  const [here, ...rest] = list().split("</section>");
  assert.match(here, />Imported</);
  assert.match(here, /Also detected in Client\.txt/);
  assert.match(rest.join(""), />Client\.txt</);
  assert.match($("campaign-save").textContent, /1 from Client\.txt · 1 imported/);
  assert.match($("campaign-total").textContent, /^2\//);
  refresh([]);
  assert.equal(list().match(/>Client\.txt</g).length, 2);
  check("gembloom", false);
  refresh(["gembloom"]);
  assert.match(list(), /Unchecked here/);
  assert.match($("campaign-total").textContent, /^1\//);
});

test("Use auto previews old checks across acts and preserves unmatched and manual-only items by default", () => {
  const key = "campaign:v1:build:a";
  const legacy = '["crowbell","gembloom","final-letter","salvage"]';
  const storage = new Map([[key, legacy]]);
  const { visit, $, list } = setup(storage);
  visit("Clearfell", "a", "Standard", ["gembloom"], ["final-letter"]);
  $("campaign-auto").click();
  const rows = $("campaign-options").querySelectorAll("input");
  assert.deepEqual(rows.map(row => [row.value, row.checked]), [
    ["crowbell", false], ["gembloom", true], ["final-letter", true],
  ]);
  $("campaign-cancel").click();
  assert.equal(storage.get(key), legacy);
  $("campaign-auto").click();
  $("campaign-apply").click();
  assert.deepEqual(JSON.parse(storage.get(key)), { checked: ["crowbell", "salvage"], unchecked: [] });
  assert.match(list(), /value="gembloom" checked/);
  visit("Clearfell", "a", "Standard", [], ["final-letter"]);
  assert.doesNotMatch(list(), /value="gembloom" checked/);
  $("campaign-auto").click();
  assert.equal($("campaign-apply").disabled, true);
  $("campaign-all").checked = true;
  $("campaign-all").change();
  $("campaign-apply").click();
  assert.deepEqual(JSON.parse(storage.get(key)), { checked: ["salvage"], unchecked: [] });
  assert.equal($("campaign-auto").disabled, true);
  const reloaded = setup(storage);
  reloaded.visit("Hunting Grounds", "a", "Standard", [], ["crowbell"]);
  assert.match(reloaded.list(), /value="crowbell" checked/);
});

test("Use auto restores an unchecked reward and cancels stale previews on build or evidence changes", () => {
  const storage = new Map();
  const { visit, $, check, list } = setup(storage);
  visit("Clearfell", "a", "Standard", ["winter-wolf"]);
  check("winter-wolf", false);
  $("campaign-auto").click();
  visit("Clearfell", "b", "Standard", []);
  assert.equal($("campaign-review").open, false);
  $("campaign-apply").click();
  assert.equal(storage.has("campaign:v1:build:b"), false);
  visit("Clearfell", "a", "Standard", ["winter-wolf"]);
  assert.match(list(), /Unchecked here/);
  $("campaign-auto").click();
  visit("Clearfell", "a", "Standard", ["winter-wolf"], ["crowbell"]);
  assert.equal($("campaign-review").open, false);
  $("campaign-auto").click();
  $("campaign-apply").click();
  assert.match(list(), /value="winter-wolf" checked/);
  assert.doesNotMatch(list(), /Unchecked here/);
  assert.equal($("campaign-auto").disabled, true);
});
