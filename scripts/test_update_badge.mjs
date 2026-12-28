// Run with node --test scripts/test_update_badge.mjs. No desktop or network access.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const ui = file => readFileSync(new URL("../ui/" + file, import.meta.url), "utf8");

async function load(readyVersion = null) {
  const html = ui("index.html");
  assert.match(html.match(/<header[\s\S]*?<\/header>/)[0], /id="update-ready"[^>]*hidden>Update ready</);
  const nodes = {};
  for (const [, id] of html.matchAll(/\bid="([^"]+)"/g)) {
    nodes[id] = {
      classList: {
        add() {}, remove() {},
        toggle(name, on) { this[name] = on; },
      },
      addEventListener(name, callback) { this[name] = callback; },
      setAttribute() {},
      scrollIntoView() { this.scrolled = true; },
    };
  }
  const listeners = {};
  const calls = [];
  const status = { available: true, automatic: true, version: "0.1.2", readyVersion };
  const window = {
    addEventListener() {},
    __TAURI__: {
      event: { async listen(name, callback) { listeners[name] = callback; } },
      core: {
        async invoke(name) {
          calls.push(name);
          if (name === "get_overlay_state") return { profiles: [], guides: [], settings: {}, templateCount: 1 };
          if (name === "update_status") return status;
          if (name !== "set_hub_mode") throw new Error(name);
        },
      },
    },
  };
  const document = {
    body: { addEventListener() {} }, getElementById: id => nodes[id],
    querySelectorAll: () => [], querySelector: () => null,
  };
  vm.runInNewContext(ui("app.js"), { document, window });
  await new Promise(resolve => setImmediate(resolve));
  const update = changes => listeners["update-status"]({ payload: { ...status, ...changes } });
  return { badge: nodes["update-ready"], nodes, update, calls };
}

test("the header uses staged version state, never message text or updater availability", async () => {
  const { badge, update } = await load();
  assert.equal(badge.hidden, true);
  for (const message of ["Downloading…", "Verification failed", "Ready on next launch.", "Up to date."]) {
    update({ message });
    assert.equal(badge.hidden, true);
  }
  update({ readyVersion: "0.1.3", automatic: false });
  assert.equal(badge.hidden, false);
  assert.match(badge.title, /v0\.1\.3/);
  update({ readyVersion: "0.1.3", busy: true, message: "Checking GitHub…" });
  assert.equal(badge.hidden, false);
  update({ readyVersion: null, automatic: false });
  assert.equal(badge.hidden, true);
});

test("a ready snapshot opens update settings without checking or restarting", async () => {
  const { badge, calls, nodes } = await load("0.1.3");
  assert.equal(badge.hidden, false);
  badge.click();
  assert.equal(nodes["hub-panel-chars"].classList.active, true);
  assert.equal(nodes["update-status"].scrolled, true);
  assert.deepEqual(calls, ["get_overlay_state", "update_status", "set_hub_mode"]);
});
