// Run with node --test scripts/test_card.mjs. No Tauri or live game required.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const ui = file => readFileSync(new URL("../ui/" + file, import.meta.url), "utf8");
const script = ui("app.js");

test("item prompts and shortcut settings follow the enabled methods", () => {
  const nodes = {};
  const document = { getElementById: id => nodes[id] ??= {} };
  const window = {};
  vm.runInNewContext(script.replace("  init();", "  Object.assign(window, { itemCheckHint, showCheckControls });"), { window, document });
  const hint = window.itemCheckHint;
  assert.equal(hint({ checkGameCopies: true }), "Hover an item and press Ctrl+Alt+C");
  assert.match(hint({ checkGameCopies: true, copyButton: "F3" }), /F3 or Ctrl\+Alt\+C/);
  assert.match(hint({ ocrEnabled: true, mouseHotkey: "Mouse5" }), /Mouse5/);
  assert.match(hint({ ocrEnabled: true, mouseHotkey: "none", checkHotkey: "Alt+E" }), /Alt\+E/);
  assert.match(hint({ checkHotkey: "Alt+E", copyButton: "F3" }), /Check clip/);
  for (const enabled of [true, false]) {
    nodes["set-game-copies"] = { checked: enabled };
    nodes["set-ocr"] = { checked: !enabled };
    window.showCheckControls();
    assert.equal(nodes["copy-controls"].hidden, !enabled);
    assert.equal(nodes["ocr-controls"].hidden, enabled);
  }
});

test("card controls used by the app exist in the page", () => {
  const ids = new Set([...ui("index.html").matchAll(/\bid="([^"]+)"/g)].map(m => m[1]));
  for (const [, id] of script.matchAll(/\$\("([\w-]+)"\)/g)) assert.ok(ids.has(id), id);
});

function card(score, code, slot = "Weapon 1") {
  return {
    item: { name: "Example" }, rawItemText: String(score), layer3Meta: { score100: 0 },
    layer1Active: {
      matchedSlot: slot, buildId: "test", compositePct: score,
      buildBreakers: code ? [{ code }] : [],
    },
  };
}

test("successive in-game checks replace a clipboard result and identify their source", () => {
  const nodes = {};
  const document = {
    getElementById: id => nodes[id] ??= {
      classList: { add() {}, remove() {}, toggle() {} },
      parentElement: {}, querySelector: () => ({}),
    },
  };
  const window = {};
  vm.runInNewContext(script.replace("  init();", "  window.render = renderVerdict;"), { document, window });
  for (const [name, source] of [["First", "clipboard"], ["Second", "hotkey"], ["Third", "hotkey"]]) {
    const verdict = card(10);
    verdict.layer1Active.deltas = {};
    window.render({
      ...verdict, rawItemText: name, checkSource: source, totalLocalMs: 1,
      item: { name, baseName: "Forge Maul", hasAdvancedModInfo: true }, layer2AltsGuides: {}, layer4Price: {},
    });
    assert.equal(nodes["item-name"].textContent, name + " · Forge Maul");
    assert.equal(nodes["source-pill"].textContent, "Advanced");
    assert.match(nodes["source-pill"].title, source === "hotkey" ? /In-game shortcut/ : /Check clip/);
  }
});

test("craft preview keeps a small item gain distinct from losing to equipped gloves", () => {
  const preview = {};
  const window = {};
  const document = { getElementById: () => preview };
  vm.runInNewContext(script.replace("  init();", "  window.render = renderCraftPreview;"), {window,document});
  const item = {rarity:"NORMAL"};
  const layer = card(-1.1, null, "Gloves").layer1Active;
  const cp = {modeled:true, itemChanges:["+1 EV"], compositePct:-1, dpsPct:0, ehpPct:-3};
  layer.craftPotential = cp;
  window.render({item}, layer);
  assert.equal(preview.hidden,false);
  assert.match(preview.innerHTML, /\+1 EV/);
  assert.match(preview.innerHTML, /vs equipped -1\.1% → .*neg.*-1\.0%/);
  assert.match(preview.innerHTML, /DPS 0\.0% · EHP -3\.0%/);
  for (const [verdict,active] of [
    [{item},null], [{item},{...layer,craftPotential:{...cp,modeled:false}}],
    [{item},{...layer,buildBreakers:[{code:"req_level"}]}],
    [{item,pobMetric:"FullDPS"},layer], [{item,checkSource:"ocr"},layer],
    [{item:{corrupted:true}},layer], [{item:{mirrored:true}},layer]
  ]) {
    window.render(verdict,active);
    assert.equal(preview.hidden,true);
    assert.equal(preview.textContent,"");
  }
});

test("comparison only names a winner for usable items in the same slot", () => {
  const nodes = {};
  const document = {
    getElementById: id => nodes[id] ??= { classList: { add() {}, remove() {} } },
  };
  const window = {};
  vm.runInNewContext(script.replace("  init();", `
    window.compare = (a, b) => {
      pinnedCompare = a;
      currentVerdict = b;
      renderCompareBar();
      return $("compare-grid").innerHTML;
    };
  `), { document, window });
  const { compare } = window;
  for (const code of ["req_level", "req_str", "req_int", "req_dex"]) {
    const blocked = card(100, code);
    for (const result of [compare(card(10), blocked), compare(blocked, card(10))]) {
      assert.match(result, /Cannot equip/);
      assert.doesNotMatch(result, /Winner/);
    }
  }
  assert.match(compare(card(10), card(30)), /Winner/);
  assert.doesNotMatch(compare(card(10), card(30, null, "Boots")), /Winner/);
});
