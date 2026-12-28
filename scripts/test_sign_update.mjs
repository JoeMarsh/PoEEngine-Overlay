// Run with node --test scripts/test_sign_update.mjs. Only disposable in-memory keys.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { generateKeyPairSync, verify } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "overlay-signing-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const dir of ["scripts", "src-tauri", "dist"]) mkdirSync(join(root, dir));
  copyFileSync(new URL("./sign_update.mjs", import.meta.url), join(root, "scripts/sign_update.mjs"));
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const secret = privateKey.export({ type: "pkcs8", format: "der" }).toString("base64");
  const x = publicKey.export({ format: "jwk" }).x;
  const pin = Buffer.from(x, "base64url").toString("base64");
  const setPin = value => writeFileSync(join(root, "src-tauri/updater.pub"), value);
  setPin(pin);
  function run(args, success, key = secret, tag = "v1.2.3") {
    const env = { GITHUB_REF_NAME: tag };
    if (key) env.OVERLAY_SIGNING_KEY = key;
    const result = spawnSync(process.execPath, ["scripts/sign_update.mjs", ...args], {
      env, cwd: root, encoding: "utf8", windowsHide: true,
    });
    assert.ifError(result.error);
    assert.ok(!result.stdout.includes(secret) && !result.stderr.includes(secret), "Secret in log");
    assert.equal(result.status, success ? 0 : 1);
    return result.stdout;
  }
  return { root, setPin, publicKey, run };
}

test("validation only signs an in-memory challenge and produces no artifacts", t => {
  const { root, run } = fixture(t);
  const files = () => readdirSync(root, { recursive: true }).sort();
  const before = files();
  assert.match(run(["validate"], true), /challenge verified/);
  run(["validate", "dist"], false);
  assert.deepEqual(files(), before);
});

test("validation rejects missing, malformed, unconfigured and mismatched keys", t => {
  const { run, setPin } = fixture(t);
  run(["validate"], false, "");
  run(["validate"], false, "invalid");
  setPin("UNCONFIGURED");
  run(["validate"], false);
  setPin(Buffer.alloc(32).toString("base64"));
  run(["validate"], false);
});

test("release signing still binds the tag, pinned key and exact inventory", t => {
  const { root, setPin, publicKey, run } = fixture(t);
  const inventory = JSON.stringify({ version: "1.2.3", files: {} });
  const dir = join(root, "dist");
  writeFileSync(join(dir, "inventory.json"), inventory);
  run(["sign", "dist"], false, undefined, "v1.2.4");
  run(["sign", "dist"], true);
  const envelope = JSON.parse(readFileSync(join(dir, "overlay-update.json"), "utf8"));
  assert.equal(envelope.payload, inventory);
  assert.ok(verify(null, Buffer.from(inventory), publicKey, Buffer.from(envelope.signature, "base64")));
  setPin("UNCONFIGURED");
  run(["sign", "dist"], false);
});
