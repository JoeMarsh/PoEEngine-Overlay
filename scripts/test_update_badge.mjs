// Run with node --test scripts/test_update_badge.mjs. No desktop or network access.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const ui = file => readFileSync(new URL("../ui/" + file, import.meta.url), "utf8");

async function load(readyVersion = null, restart = () => {}) {
  const html = ui("index.html");
  assert.match(html.match(/<header[\s\S]*?<\/header>/)[0], /id="update-ready"[^>]*hidden>Update ready</);
  const nodes = {};
  for (const [, id] of html.matchAll(/\bid="([^"]+)"/g)) {
    nodes[id] = {
      classList: {
        add() {}, remove() {}, contains(name) { return !!this[name]; },
        toggle(name, on) { this[name] = on; },
      },
      addEventListener(name, callback) { this[name] = callback; },
      setAttribute() {}, replaceChildren() {}, add() {},
      scrollIntoView() { this.scrolled = true; },
    };
  }
  const listeners = {};
  const calls = [];
  const status = { available: true, automatic: true, version: "0.1.2", phase: "idle", readyVersion };
  const window = {
    addEventListener() {},
    __TAURI__: {
      event: { async listen(name, callback) { listeners[name] = callback; } },
      core: {
        async invoke(name, args) {
          calls.push(name);
          if (name === "get_overlay_state") return { profiles: [], guides: [], settings: {}, templateCount: 1 };
          if (name === "update_status") return status;
          if (name === "restart_for_update") return restart(args);
          if (name === "check_for_update") return;
          if (name !== "set_hub_mode") throw new Error(name);
        },
      },
    },
  };
  const document = {
    body: { addEventListener() {} }, getElementById: id => nodes[id],
    querySelectorAll: () => [], querySelector: () => null,
  };
  vm.runInNewContext(ui("app.js"), { document, window, Option: class {}, fetch: async () => ({ json: async () => JSON.parse(ui("campaign.json")) }) });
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
  update({ readyVersion: "0.1.3", phase: "checking", message: "Checking GitHub…" });
  assert.equal(badge.hidden, false);
  update({ readyVersion: null, automatic: false });
  assert.equal(badge.hidden, true);
});

test("the button follows updater phases and retry checks without restarting", async () => {
  const { nodes, calls, update } = await load();
  const button = nodes["btn-update"];
  assert.equal(button.textContent, "Check for updates");
  for (const [phase, label] of [["checking", "Checking…"], ["downloading", "Downloading…"]]) {
    update({ phase });
    assert.equal(button.textContent, label);
    assert.equal(button.disabled, true);
    await button.click();
  }
  update({ phase: "retry" });
  assert.equal(button.textContent, "Retry update");
  assert.equal(button.disabled, false);
  await button.click();
  assert.deepEqual(calls, ["get_overlay_state", "update_status", "check_for_update"]);
  update({ readyVersion: "0.1.3" });
  assert.equal(button.textContent, "Restart to update");
  assert.equal(button.disabled, false);
  update({ readyVersion: null, automatic: false });
  assert.equal(button.textContent, "Check for updates");
});

test("restart is single-shot, version-bound and recovers from rejected verification", async () => {
  const attempts = [];
  const { nodes, badge } = await load("0.1.3", args => {
    attempts.push(args.version);
    return { available: true, version: "0.1.2", phase: "retry", message: "Verification failed" };
  });
  const button = nodes["btn-update"];
  const first = button.click();
  const second = button.click();
  assert.equal(button.textContent, "Restarting…");
  assert.equal(button.disabled, true);
  assert.equal(nodes["auto-update"].disabled, true);
  await Promise.all([first, second]);
  assert.deepEqual(attempts, ["0.1.3"]);
  assert.equal(badge.hidden, true);
  assert.equal(button.textContent, "Retry update");
  assert.equal(button.disabled, false);
  assert.equal(nodes["auto-update"].disabled, false);
});

test("a ready snapshot opens update settings without checking or restarting", async () => {
  const { badge, calls, nodes } = await load("0.1.3");
  assert.equal(badge.hidden, false);
  badge.click();
  assert.equal(nodes["hub-panel-chars"].classList.active, true);
  assert.equal(nodes["update-status"].scrolled, true);
  assert.deepEqual(calls, ["get_overlay_state", "update_status", "set_hub_mode"]);
});
